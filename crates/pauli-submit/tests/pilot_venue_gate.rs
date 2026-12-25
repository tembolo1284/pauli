#![cfg(feature = "live-trading")]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use pauli_submit::approval::ApprovedPlan;
use pauli_submit::guard::claim_once;
use pauli_submit::now_millis;
use pauli_submit::pilot::PilotReview;
use pauli_submit::pilot::venue::rehearse;
use pauli_submit::plan::{PlanDraft, PlanMode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        loop {
            let number = NEXT_ID.fetch_add(1, Ordering::Relaxed);

            let root = fs::canonicalize(std::env::temp_dir()).expect("resolve test temp dir");
            let path = root.join(format!(
                "pauli-pilot-venue-gate-{}-{number}",
                std::process::id(),
            ));

            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    continue;
                }
                Err(error) => panic!("cannot create test directory: {error}"),
            }
        }
    }

    fn claims(&self) -> PathBuf {
        self.0.join("claims")
    }

    fn locks(&self) -> PathBuf {
        self.0.join("locks")
    }

    fn missing_credentials(&self) -> PathBuf {
        self.0.join("missing-credentials.env")
    }

    fn create_state_directories(&self) {
        fs::create_dir(self.claims()).unwrap();
        fs::create_dir(self.locks()).unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fixture() -> Value {
    serde_json::from_str(include_str!("../fixtures/pilot-preview-record.json")).unwrap()
}

fn fresh_record(now: u64) -> Value {
    let mut record = fixture();

    record["recorded_at_ms"] = json!(now);

    record["book"]["venue_time_ms"] = json!(now);
    record["book"]["requested_at_ms"] = json!(now);
    record["book"]["received_at_ms"] = json!(now);

    record
}

fn write_evidence(path: &Path, record: &Value) {
    let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(record).unwrap()),);

    fs::write(
        path,
        serde_json::to_vec(&json!({
            "version": 1,
            "sha256": digest,
            "record": record,
        }))
        .unwrap(),
    )
    .unwrap();
}

fn fresh_review(scratch: &Scratch) -> PilotReview {
    let now = now_millis().unwrap();
    let path = scratch.0.join("preview.json");

    write_evidence(&path, &fresh_record(now));

    PilotReview::load(path, "BTC-USD", "2.02", now).unwrap()
}

#[test]
fn expired_review_fails_before_credentials() {
    let scratch = Scratch::new();
    let path = scratch.0.join("expired-preview.json");

    write_evidence(&path, &fixture());

    let review = PilotReview::load(path, "BTC-USD", "2.02", 2_000).unwrap();

    let error = rehearse(
        &review,
        scratch.missing_credentials(),
        scratch.claims(),
        scratch.locks(),
    )
    .unwrap_err();

    assert!(error.to_string().contains("not currently valid"), "{error}",);
}

#[test]
fn missing_claim_directory_is_not_created() {
    let scratch = Scratch::new();
    let review = fresh_review(&scratch);

    fs::create_dir(scratch.locks()).unwrap();

    let error = rehearse(
        &review,
        scratch.missing_credentials(),
        scratch.claims(),
        scratch.locks(),
    )
    .unwrap_err();

    assert!(
        error
            .to_string()
            .contains("claim directory must already exist"),
        "{error}",
    );

    assert!(!scratch.claims().exists());
}

#[test]
fn identical_claim_and_lock_directories_are_rejected() {
    let scratch = Scratch::new();

    scratch.create_state_directories();

    let review = fresh_review(&scratch);

    let error = rehearse(
        &review,
        scratch.missing_credentials(),
        scratch.claims(),
        scratch.claims(),
    )
    .unwrap_err();

    assert!(error.to_string().contains("must be distinct"), "{error}",);
}

#[test]
fn unresolved_other_attempt_blocks_rehearsal() {
    let scratch = Scratch::new();

    scratch.create_state_directories();

    let review = fresh_review(&scratch);

    let now = now_millis().unwrap();
    let path = scratch.0.join("other-preview.json");

    let mut record = fresh_record(now);

    record["order_payload"]["client_order_id"] = json!("fictional-other-attempt");

    write_evidence(&path, &record);

    let draft =
        PlanDraft::from_preview_evidence(&path, PlanMode::SupervisedLive, now, 60_000, 30_000)
            .unwrap();

    let confirmation = draft.confirmation_text();

    let approved =
        ApprovedPlan::approve(draft, "synthetic-test-operator", &confirmation, now).unwrap();

    drop(claim_once(scratch.claims(), approved, now).unwrap());

    let error = rehearse(
        &review,
        scratch.missing_credentials(),
        scratch.claims(),
        scratch.locks(),
    )
    .unwrap_err();

    assert!(
        error.to_string().contains("unresolved local portfolio"),
        "{error}",
    );

    assert_eq!(fs::read_dir(scratch.claims()).unwrap().count(), 1,);
}

#[test]
fn clear_admission_does_not_claim_before_credentials() {
    let scratch = Scratch::new();

    scratch.create_state_directories();

    let review = fresh_review(&scratch);

    let error = rehearse(
        &review,
        scratch.missing_credentials(),
        scratch.claims(),
        scratch.locks(),
    )
    .unwrap_err();

    assert!(
        error.to_string().contains("cannot open credential file"),
        "{error}",
    );

    assert_eq!(fs::read_dir(scratch.claims()).unwrap().count(), 0,);
}
