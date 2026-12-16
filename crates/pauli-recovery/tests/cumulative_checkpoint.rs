use std::fs;
use std::num::{NonZeroU64, NonZeroUsize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use pauli_coinbase::history::{HistoricalFill, HistoricalOrder};
use pauli_core::ClientOrderId;
use pauli_core::InstrumentId;
use pauli_core::Quantity;
use pauli_core::codec::decode;
use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::replay::replay;
use pauli_reconcile::build_execution_plan;
use pauli_reconcile::cumulative::{
    CumulativeAssessment, QuantityAgreement, StatusAgreement, check_cumulative,
};
use pauli_recovery::{RecoveryInput, publish_checkpoint, recover_checkpoint};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        loop {
            let number = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("pauli-cumulative-{}-{number}", std::process::id()));

            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    continue;
                }
                Err(error) => panic!("cannot create test directory: {error}"),
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn input() -> RecoveryInput {
    serde_json::from_str(include_str!("../fixtures/recovery.json")).unwrap()
}

fn destination(short: bool) -> HistoricalOrder {
    let text = if short {
        include_str!("../fixtures/destination-order-short.json")
    } else {
        include_str!("../fixtures/destination-order.json")
    };

    serde_json::from_str(text).unwrap()
}

fn assessment(input: &RecoveryInput, destination: &HistoricalOrder) -> CumulativeAssessment {
    let metadata = &input.instrument;

    let spec = InstrumentSpec::new(
        InstrumentId::new(metadata.instrument_id.clone()).unwrap(),
        metadata.destination_symbol.clone(),
        DecimalIncrement::new(
            NonZeroU64::new(metadata.quantity_atoms).unwrap(),
            metadata.quantity_scale,
        )
        .unwrap(),
        DecimalIncrement::new(
            NonZeroU64::new(metadata.price_atoms).unwrap(),
            metadata.price_scale,
        )
        .unwrap(),
        Quantity::new(metadata.minimum_lots).unwrap(),
    )
    .unwrap();

    let records = input
        .baseline_records
        .iter()
        .map(|line| decode(line).unwrap())
        .collect::<Vec<_>>();

    let baseline = replay(NonZeroUsize::new(input.capacity).unwrap(), &records).unwrap();

    let id = ClientOrderId::new(input.client_order_id.clone()).unwrap();
    let tracked = baseline.get(&id).unwrap();

    let fills = input
        .source_fills
        .iter()
        .cloned()
        .map(|value| serde_json::from_value::<HistoricalFill>(value).unwrap())
        .collect::<Vec<_>>();

    let plan = build_execution_plan(&spec, tracked.order(), &input.venue_order_id, &fills).unwrap();

    check_cumulative(&spec, &plan, tracked, destination).unwrap()
}

#[test]
fn complete_checkpoint_agrees_with_destination_quantity() {
    let scratch = Scratch::new();
    let path = scratch.0.join("checkpoint");
    let input = input();

    publish_checkpoint(&path, &input).unwrap();
    let recovered = recover_checkpoint(&path).unwrap();
    let result = assessment(&input, &destination(false));

    assert!(result.is_consistent());
    assert_eq!(recovered.tracked_order.filled_lots(), result.recovered_lots);
}

#[test]
fn valid_checkpoint_can_still_be_missing_destination_executions() {
    let scratch = Scratch::new();
    let path = scratch.0.join("checkpoint");
    let mut input = input();
    input.source_fills.pop();

    publish_checkpoint(&path, &input).unwrap();

    // Integrity succeeds even though the supplied evidence is incomplete.
    let recovered = recover_checkpoint(&path).unwrap();
    assert_eq!(recovered.tracked_order.filled_lots(), 40);

    let result = assessment(&input, &destination(false));

    assert_eq!(
        result.quantity,
        QuantityAgreement::MissingExecutions { lots: 60 }
    );
    assert!(!result.is_consistent());
}

#[test]
fn checkpoint_integrity_does_not_override_conflicting_order_report() {
    let scratch = Scratch::new();
    let path = scratch.0.join("checkpoint");
    let input = input();

    publish_checkpoint(&path, &input).unwrap();
    assert!(recover_checkpoint(&path).is_ok());

    let result = assessment(&input, &destination(true));

    assert_eq!(result.quantity, QuantityAgreement::LocalAhead { lots: 10 });
    assert_eq!(result.status, StatusAgreement::Conflict);
    assert!(!result.is_consistent());
}
