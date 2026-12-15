//! Publishes and recovers an offline reconciliation checkpoint.
//!
//! Pass a new directory path. Its parent must already exist.

use std::path::PathBuf;

use pauli_recovery::{RecoveryInput, RecoveryResult, publish_checkpoint, recover_checkpoint};

fn main() -> RecoveryResult<()> {
    let mut arguments = std::env::args_os().skip(1);

    let directory = arguments
        .next()
        .map(PathBuf::from)
        .ok_or("provide one new checkpoint directory path")?;

    if arguments.next().is_some() {
        return Err("expected exactly one directory path".into());
    }

    let input: RecoveryInput = serde_json::from_str(include_str!("../fixtures/recovery.json"))?;

    let published = publish_checkpoint(&directory, &input)?;

    println!(
        "Published: records={} source_fills={} status={:?}",
        published.record_count,
        published.source_fill_count,
        published.tracked_order.status(),
    );

    let recovered = recover_checkpoint(&directory)?;

    println!(
        "Recovered: filled_lots={} executions={} status={:?}",
        recovered.tracked_order.filled_lots(),
        recovered.tracked_order.execution_count(),
        recovered.tracked_order.status(),
    );

    println!("Checkpoint: {}", directory.display());
    println!("Source evidence and journal verified.");
    println!("Offline operation complete; no orders submitted.");

    Ok(())
}
