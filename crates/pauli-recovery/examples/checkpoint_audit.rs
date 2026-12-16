//! Read-only checkpoint integrity and cumulative quantity audit.
//!
//! The checkpoint must remain quiescent during this operation.
//!
//! Usage:
//! cargo run -p pauli-recovery --example checkpoint_audit -- \
//!     CHECKPOINT_DIRECTORY DESTINATION_ORDER_JSON
//!
//! Destination order JSON is supplied evidence, not an authenticated
//! live request.

use std::fs::File;
use std::io::Read;
use std::num::{NonZeroU64, NonZeroUsize};
use std::path::Path;

use pauli_coinbase::history::{HistoricalFill, HistoricalOrder};
use pauli_core::ClientOrderId;
use pauli_core::InstrumentId;
use pauli_core::Quantity;
use pauli_core::codec::decode;
use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::replay::replay;
use pauli_reconcile::build_execution_plan;
use pauli_reconcile::cumulative::check_cumulative;
use pauli_recovery::{RecoveryInput, RecoveryResult, recover_checkpoint};
use serde::de::DeserializeOwned;

fn main() -> RecoveryResult<()> {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();

    if arguments.len() != 2 {
        return Err("provide CHECKPOINT_DIRECTORY and DESTINATION_ORDER_JSON".into());
    }

    let directory = Path::new(&arguments[0]);
    let recovered = recover_checkpoint(directory)?;

    let input: RecoveryInput = read_json(&directory.join("evidence.json"))?;

    let destination: HistoricalOrder = read_json(Path::new(&arguments[1]))?;

    let metadata = &input.instrument;

    let spec = InstrumentSpec::new(
        InstrumentId::new(metadata.instrument_id.clone())?,
        metadata.destination_symbol.clone(),
        DecimalIncrement::new(
            NonZeroU64::new(metadata.quantity_atoms).ok_or("zero quantity increment")?,
            metadata.quantity_scale,
        )?,
        DecimalIncrement::new(
            NonZeroU64::new(metadata.price_atoms).ok_or("zero price increment")?,
            metadata.price_scale,
        )?,
        Quantity::new(metadata.minimum_lots)?,
    )?;

    let records = input
        .baseline_records
        .iter()
        .map(|line| decode(line))
        .collect::<Result<Vec<_>, _>>()?;

    let baseline = replay(
        NonZeroUsize::new(input.capacity).ok_or("zero capacity")?,
        &records,
    )?;

    let id = ClientOrderId::new(input.client_order_id.clone())?;
    let tracked = baseline.get(&id).ok_or("target order not found")?;

    let fills = input
        .source_fills
        .iter()
        .cloned()
        .map(serde_json::from_value::<HistoricalFill>)
        .collect::<Result<Vec<_>, _>>()?;

    let plan = build_execution_plan(&spec, tracked.order(), &input.venue_order_id, &fills)?;

    let result = check_cumulative(&spec, &plan, tracked, &destination)?;

    if recovered.tracked_order.filled_lots() != result.recovered_lots {
        return Err("checkpoint and audit reconstruction disagree".into());
    }

    println!("Checkpoint integrity: verified");
    println!("Destination filled lots: {}", result.destination_lots);
    println!("Recovered filled lots: {}", result.recovered_lots);
    println!("Quantity agreement: {:?}", result.quantity);
    println!("Status agreement: {:?}", result.status);
    println!("Selected checks consistent: {}", result.is_consistent());

    if !result.is_consistent() {
        return Err("cumulative audit requires investigation".into());
    }

    println!("Read-only audit complete; no trading authorization implied.");

    Ok(())
}

fn read_json<T: DeserializeOwned>(path: &Path) -> RecoveryResult<T> {
    const LIMIT: usize = 32 * 1024 * 1024;

    let mut bytes = Vec::new();

    File::open(path)?
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut bytes)?;

    if bytes.len() > LIMIT {
        return Err("audit input exceeds size limit".into());
    }

    Ok(serde_json::from_slice(&bytes)?)
}
