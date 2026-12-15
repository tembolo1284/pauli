use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use pauli_core::lifecycle::OrderStatus;
use pauli_recovery::{RecoveryInput, publish_checkpoint, recover_checkpoint};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct Scratch {
    directory: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        loop {
            let number = NEXT_ID.fetch_add(1, Ordering::Relaxed);

            let directory = std::env::temp_dir()
                .join(format!("pauli-checkpoint-{}-{number}", std::process::id()));

            match fs::create_dir(&directory) {
                Ok(()) => return Self { directory },
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    continue;
                }
                Err(error) => panic!("cannot create test directory: {error}"),
            }
        }
    }

    fn checkpoint(&self) -> PathBuf {
        self.directory.join("checkpoint")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn input() -> RecoveryInput {
    serde_json::from_str(include_str!("../fixtures/recovery.json")).unwrap()
}

#[test]
fn published_checkpoint_recovers_execution_state() {
    let scratch = Scratch::new();
    let input = input();

    let published = publish_checkpoint(scratch.checkpoint(), &input).unwrap();

    let recovered = recover_checkpoint(scratch.checkpoint()).unwrap();

    assert_eq!(published.record_count, 5);
    assert_eq!(recovered.record_count, 5);
    assert_eq!(recovered.tracked_order.status(), OrderStatus::Filled);
    assert_eq!(recovered.tracked_order.filled_lots(), 100);
    assert_eq!(recovered.tracked_order.execution_count(), 2);
}

#[test]
fn duplicate_evidence_does_not_duplicate_executions() {
    let scratch = Scratch::new();
    let mut input = input();
    input.source_fills.push(input.source_fills[0].clone());

    publish_checkpoint(scratch.checkpoint(), &input).unwrap();

    let recovered = recover_checkpoint(scratch.checkpoint()).unwrap();

    assert_eq!(recovered.source_fill_count, 3);
    assert_eq!(recovered.duplicate_reports, 1);
    assert_eq!(recovered.tracked_order.filled_lots(), 100);
    assert_eq!(recovered.tracked_order.execution_count(), 2);
}

#[test]
fn existing_checkpoint_is_not_overwritten() {
    let scratch = Scratch::new();
    let input = input();

    publish_checkpoint(scratch.checkpoint(), &input).unwrap();

    assert!(publish_checkpoint(scratch.checkpoint(), &input).is_err());

    assert!(recover_checkpoint(scratch.checkpoint()).is_ok());
}

#[test]
fn missing_commit_marker_blocks_recovery() {
    let scratch = Scratch::new();

    publish_checkpoint(scratch.checkpoint(), &input()).unwrap();
    fs::remove_file(scratch.checkpoint().join("COMMITTED")).unwrap();

    assert!(recover_checkpoint(scratch.checkpoint()).is_err());
}

#[test]
fn modified_fee_evidence_is_detected() {
    let scratch = Scratch::new();

    publish_checkpoint(scratch.checkpoint(), &input()).unwrap();

    let path = scratch.checkpoint().join("evidence.json");
    let mut evidence: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();

    evidence["source_fills"][0]["commission"] = serde_json::json!("123.45");

    fs::write(path, serde_json::to_vec(&evidence).unwrap()).unwrap();

    assert!(recover_checkpoint(scratch.checkpoint()).is_err());
}

#[test]
fn truncated_journal_is_detected() {
    let scratch = Scratch::new();

    publish_checkpoint(scratch.checkpoint(), &input()).unwrap();

    let path = scratch.checkpoint().join("journal.bin");
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    let length = file.metadata().unwrap().len();

    file.set_len(length - 1).unwrap();
    drop(file);

    assert!(recover_checkpoint(scratch.checkpoint()).is_err());
}

#[test]
fn invalid_plan_does_not_create_a_checkpoint_directory() {
    let scratch = Scratch::new();
    let mut input = input();
    input.source_fills[0]["size"] = serde_json::json!("1");

    assert!(publish_checkpoint(scratch.checkpoint(), &input).is_err());

    assert!(!scratch.checkpoint().exists());
}

#[test]
fn repeated_recovery_does_not_change_files_or_state() {
    let scratch = Scratch::new();

    publish_checkpoint(scratch.checkpoint(), &input()).unwrap();

    let before = fs::read(scratch.checkpoint().join("journal.bin")).unwrap();

    for _ in 0..3 {
        let recovered = recover_checkpoint(scratch.checkpoint()).unwrap();

        assert_eq!(recovered.tracked_order.filled_lots(), 100);
        assert_eq!(recovered.tracked_order.execution_count(), 2);
    }

    let after = fs::read(scratch.checkpoint().join("journal.bin")).unwrap();

    assert_eq!(before, after);
}
