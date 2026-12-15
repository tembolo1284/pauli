//! Immutable reconciliation checkpoints.
//!
//! Each checkpoint contains:
//! - evidence.json: instrument units, baseline records and source fills.
//! - journal.bin: baseline records followed by normalized executions.
//! - COMMITTED: version and SHA-256 hashes for the other files.
//!
//! Publication uses a new directory. Existing paths are never reused.
//! Recovery requires a quiescent checkpoint.
//!
//! This does not provide existing-journal append, fee accounting,
//! authenticated evidence, or permission to resume live trading.

use std::error::Error;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::num::{NonZeroU64, NonZeroUsize};
use std::path::Path;

use pauli_coinbase::history::HistoricalFill;
use pauli_core::ClientOrderId;
use pauli_core::InstrumentId;
use pauli_core::Quantity;
use pauli_core::codec::decode;
use pauli_core::coordinator::Coordinator;
use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::journal::read_records;
use pauli_core::lifecycle::{OrderEvent, TrackedOrder};
use pauli_core::replay::{RecordAction, ReplayRecord, replay};
use pauli_reconcile::build_execution_plan;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub type RecoveryResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

const VERSION: u32 = 1;
const MAX_BASE_RECORDS: usize = 10_000;
const MAX_SOURCE_FILLS: usize = 10_000;
const MAX_FINAL_RECORDS: usize = 20_000;
const MAX_FILE_BYTES: usize = 32 * 1024 * 1024;

/// Exact units retained alongside execution evidence.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredInstrument {
    pub instrument_id: String,
    pub destination_symbol: String,
    pub quantity_atoms: u64,
    pub quantity_scale: u32,
    pub price_atoms: u64,
    pub price_scale: u32,
    pub minimum_lots: u64,
}

impl StoredInstrument {
    fn spec(&self) -> RecoveryResult<InstrumentSpec> {
        let quantity_atoms =
            NonZeroU64::new(self.quantity_atoms).ok_or("quantity increment must be positive")?;

        let price_atoms =
            NonZeroU64::new(self.price_atoms).ok_or("price increment must be positive")?;

        Ok(InstrumentSpec::new(
            InstrumentId::new(self.instrument_id.clone())?,
            self.destination_symbol.clone(),
            DecimalIncrement::new(quantity_atoms, self.quantity_scale)?,
            DecimalIncrement::new(price_atoms, self.price_scale)?,
            Quantity::new(self.minimum_lots)?,
        )?)
    }
}

/// Source evidence for one order in one declared account namespace.
///
/// account_label is an operator-supplied namespace. It is not proof of
/// authenticated Coinbase account identity.
///
/// Source fill JSON is retained, including fields not currently used
/// by the normalizer.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryInput {
    pub version: u32,
    pub account_label: String,
    pub capacity: usize,
    pub client_order_id: String,
    pub venue_order_id: String,
    pub instrument: StoredInstrument,
    pub baseline_records: Vec<String>,
    pub source_fills: Vec<serde_json::Value>,
}

#[derive(Debug)]
pub struct RecoveryCheckpoint {
    pub tracked_order: TrackedOrder,
    pub record_count: usize,
    pub source_fill_count: usize,
    pub duplicate_reports: usize,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Seal {
    version: u32,
    evidence_sha256: String,
    journal_sha256: String,
}

/// Validates everything before creating a new checkpoint directory.
///
/// An I/O error can leave an incomplete directory. It is retained for
/// inspection and must not be reused.
///
/// Success means file synchronization completed and, on Unix, the
/// checkpoint directory and its parent were synchronized.
pub fn publish_checkpoint(
    directory: impl AsRef<Path>,
    input: &RecoveryInput,
) -> RecoveryResult<RecoveryCheckpoint> {
    let directory = directory.as_ref();
    let (records, checkpoint) = reconstruct(input)?;

    let evidence = serde_json::to_vec_pretty(input)?;

    if evidence.len() > MAX_FILE_BYTES {
        return Err("evidence exceeds file size limit".into());
    }

    fs::create_dir(directory)?;

    write_new(&directory.join("evidence.json"), &evidence)?;

    let capacity = NonZeroUsize::new(input.capacity).ok_or("capacity must be positive")?;

    {
        let mut coordinator = Coordinator::create(directory.join("journal.bin"), capacity)?;

        for record in &records {
            match record.action() {
                RecordAction::Register(order) => {
                    coordinator.register(order.clone())?;
                }
                RecordAction::Event {
                    client_order_id,
                    event,
                } => {
                    coordinator.apply(client_order_id, event.clone())?;
                }
            }

            if coordinator.last_sequence() != record.sequence() {
                return Err("coordinator sequence mismatch".into());
            }
        }
    }

    let journal = read_bounded(&directory.join("journal.bin"), MAX_FILE_BYTES)?;

    let seal = Seal {
        version: VERSION,
        evidence_sha256: digest(&evidence),
        journal_sha256: digest(&journal),
    };

    // The marker is written only after evidence and journal writes
    // have completed successfully.
    write_new(&directory.join("COMMITTED"), &serde_json::to_vec(&seal)?)?;

    sync_directory(directory)?;

    let parent = directory
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    sync_directory(parent)?;

    Ok(checkpoint)
}

/// Verifies an immutable checkpoint and reconstructs its order state.
///
/// A missing, incomplete or corrupt file fails recovery.
/// Checksums detect modification but do not authenticate the author.
///
/// Recovery does not submit orders, append records or change files.
pub fn recover_checkpoint(directory: impl AsRef<Path>) -> RecoveryResult<RecoveryCheckpoint> {
    let directory = directory.as_ref();

    let seal: Seal = serde_json::from_slice(&read_bounded(&directory.join("COMMITTED"), 4096)?)?;

    if seal.version != VERSION {
        return Err("unsupported checkpoint seal version".into());
    }

    let evidence = read_bounded(&directory.join("evidence.json"), MAX_FILE_BYTES)?;

    let journal = read_bounded(&directory.join("journal.bin"), MAX_FILE_BYTES)?;

    if digest(&evidence) != seal.evidence_sha256 {
        return Err("evidence checksum mismatch".into());
    }

    if digest(&journal) != seal.journal_sha256 {
        return Err("journal checksum mismatch".into());
    }

    let input: RecoveryInput = serde_json::from_slice(&evidence)?;
    let (expected_records, checkpoint) = reconstruct(&input)?;

    let actual_records = read_records(directory.join("journal.bin"), MAX_FINAL_RECORDS)?;

    if actual_records != expected_records {
        return Err("journal does not match reconstructed evidence".into());
    }

    Ok(checkpoint)
}

fn reconstruct(input: &RecoveryInput) -> RecoveryResult<(Vec<ReplayRecord>, RecoveryCheckpoint)> {
    if input.version != VERSION {
        return Err("unsupported evidence version".into());
    }

    if input.account_label.trim().is_empty() || input.account_label.len() > 128 {
        return Err("invalid account namespace label".into());
    }

    if input.capacity == 0 || input.capacity > MAX_BASE_RECORDS {
        return Err("capacity is outside supported bounds".into());
    }

    if input.baseline_records.len() > MAX_BASE_RECORDS
        || input.source_fills.len() > MAX_SOURCE_FILLS
    {
        return Err("checkpoint record limit exceeded".into());
    }

    let capacity = NonZeroUsize::new(input.capacity).ok_or("capacity must be positive")?;

    let client_id = ClientOrderId::new(input.client_order_id.clone())?;

    let spec = input.instrument.spec()?;

    let mut records = input
        .baseline_records
        .iter()
        .map(|line| decode(line))
        .collect::<Result<Vec<_>, _>>()?;

    let baseline = replay(capacity, &records)?;

    let tracked = baseline
        .get(&client_id)
        .ok_or("target order is missing from baseline")?;

    let source_fills = input
        .source_fills
        .iter()
        .cloned()
        .map(serde_json::from_value::<HistoricalFill>)
        .collect::<Result<Vec<_>, _>>()?;

    let plan = build_execution_plan(&spec, tracked.order(), &input.venue_order_id, &source_fills)?;

    let candidate = plan.preview(tracked)?;

    for execution in plan.executions() {
        let sequence = u64::try_from(records.len())?
            .checked_add(1)
            .ok_or("checkpoint sequence overflow")?;

        records.push(ReplayRecord::new(
            sequence,
            RecordAction::Event {
                client_order_id: client_id.clone(),
                event: OrderEvent::Execution(execution.fill.clone()),
            },
        ));
    }

    if records.len() > MAX_FINAL_RECORDS {
        return Err("final journal record limit exceeded".into());
    }

    // Validate the complete multi-order journal, not just the target.
    let recovered = replay(capacity, &records)?;
    let final_order = recovered
        .get(&client_id)
        .ok_or("target order missing after replay")?;

    if final_order.status() != candidate.status()
        || final_order.filled_lots() != candidate.filled_lots()
        || final_order.execution_count() != candidate.execution_count()
    {
        return Err("preview and replay disagree".into());
    }

    let checkpoint = RecoveryCheckpoint {
        tracked_order: final_order.clone(),
        record_count: records.len(),
        source_fill_count: input.source_fills.len(),
        duplicate_reports: plan.duplicate_reports(),
    };

    Ok((records, checkpoint))
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn write_new(path: &Path, bytes: &[u8]) -> RecoveryResult<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;

    Ok(())
}

fn read_bounded(path: &Path, limit: usize) -> RecoveryResult<Vec<u8>> {
    let file = File::open(path)?;
    let mut bytes = Vec::new();

    file.take(u64::try_from(limit)? + 1)
        .read_to_end(&mut bytes)?;

    if bytes.len() > limit {
        return Err("checkpoint file exceeds size limit".into());
    }

    Ok(bytes)
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> RecoveryResult<()> {
    File::open(path)?.sync_all()?;
    Ok(())
}

#[cfg(not(unix))]
fn sync_directory(_path: &Path) -> RecoveryResult<()> {
    // Equivalent directory-entry durability is not established here
    // for non-Unix platforms.
    Ok(())
}
