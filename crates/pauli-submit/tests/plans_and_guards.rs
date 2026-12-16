use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use pauli_coinbase::submission::{SubmissionOutcome, UncertainReason};
use pauli_submit::approval::ApprovedPlan;
use pauli_submit::guard::claim_once;
use pauli_submit::plan::{PlanDraft, PlanMode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        loop {
            let number = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("pauli-submit-{}-{number}", std::process::id()));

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

fn record() -> Value {
    serde_json::from_str(include_str!("../fixtures/preview-record.json")).unwrap()
}

fn write_evidence(path: &Path, record: Value) {
    let hash = format!("{:x}", Sha256::digest(serde_json::to_vec(&record).unwrap()));

    fs::write(
        path,
        serde_json::to_vec(&json!({
            "version": 1,
            "sha256": hash,
            "record": record
        }))
        .unwrap(),
    )
    .unwrap();
}

fn draft(path: &Path) -> PlanDraft {
    PlanDraft::from_preview_evidence(path, PlanMode::OfflineOnly, 2_000, 10_000, 5_000).unwrap()
}

fn approve(plan: PlanDraft) -> ApprovedPlan {
    let confirmation = plan.confirmation_text();

    ApprovedPlan::approve(plan, "test-operator", &confirmation, 2_100).unwrap()
}

#[test]
fn exact_confirmation_and_approval_round_trip() {
    let scratch = Scratch::new();
    let evidence = scratch.0.join("preview.json");
    let approval = scratch.0.join("approved.json");

    write_evidence(&evidence, record());

    let plan = draft(&evidence);
    let digest = plan.digest().to_owned();

    approve(plan).save_new(&approval).unwrap();

    let loaded = ApprovedPlan::load(&approval, 2_200).unwrap();

    assert_eq!(loaded.plan().digest(), digest);
    assert_eq!(loaded.plan().mode(), PlanMode::OfflineOnly);
}

#[test]
fn incorrect_confirmation_is_rejected() {
    let scratch = Scratch::new();
    let evidence = scratch.0.join("preview.json");
    write_evidence(&evidence, record());

    assert!(ApprovedPlan::approve(draft(&evidence), "operator", "APPROVE", 2_100,).is_err());
}

#[test]
fn expired_plan_cannot_be_approved() {
    let scratch = Scratch::new();
    let evidence = scratch.0.join("preview.json");
    write_evidence(&evidence, record());

    let plan = draft(&evidence);
    let confirmation = plan.confirmation_text();

    assert!(ApprovedPlan::approve(plan, "operator", &confirmation, 7_000).is_err());
}

#[test]
fn failed_local_or_venue_checks_block_plan_creation() {
    let scratch = Scratch::new();
    let evidence = scratch.0.join("preview.json");

    let mut local_failure = record();
    local_failure["local_preflight_passed"] = json!(false);
    write_evidence(&evidence, local_failure);

    assert!(
        PlanDraft::from_preview_evidence(&evidence, PlanMode::OfflineOnly, 2_000, 10_000, 5_000,)
            .is_err()
    );

    let mut venue_failure = record();
    venue_failure["preview"]["errs"] = json!(["FICTIONAL_FAILURE"]);
    write_evidence(&evidence, venue_failure);

    assert!(
        PlanDraft::from_preview_evidence(&evidence, PlanMode::OfflineOnly, 2_000, 10_000, 5_000,)
            .is_err()
    );
}

#[test]
fn stale_evidence_is_rejected() {
    let scratch = Scratch::new();
    let evidence = scratch.0.join("preview.json");
    write_evidence(&evidence, record());

    assert!(
        PlanDraft::from_preview_evidence(&evidence, PlanMode::OfflineOnly, 20_000, 10_000, 5_000,)
            .is_err()
    );
}

#[test]
fn changed_approved_payload_is_detected() {
    let scratch = Scratch::new();
    let evidence = scratch.0.join("preview.json");
    let approval = scratch.0.join("approved.json");

    write_evidence(&evidence, record());
    approve(draft(&evidence)).save_new(&approval).unwrap();

    let mut value: Value = serde_json::from_slice(&fs::read(&approval).unwrap()).unwrap();

    value["plan"]["evidence_record"]["order_payload"]["side"] = json!("SELL");

    fs::write(&approval, serde_json::to_vec(&value).unwrap()).unwrap();

    assert!(ApprovedPlan::load(&approval, 2_200).is_err());
}

#[test]
fn claim_blocks_a_second_attempt_even_after_permit_is_dropped() {
    let scratch = Scratch::new();
    let evidence = scratch.0.join("preview.json");
    write_evidence(&evidence, record());

    let approved = approve(draft(&evidence));

    let permit = claim_once(&scratch.0, approved.clone(), 2_200).unwrap();
    let claim_path = permit.attempt_path().to_owned();

    drop(permit);

    assert!(claim_path.exists());
    assert!(claim_once(&scratch.0, approved, 2_300).is_err());
}

#[test]
fn changing_plan_digest_does_not_bypass_client_id_claim() {
    let scratch = Scratch::new();
    let first_evidence = scratch.0.join("first.json");
    let second_evidence = scratch.0.join("second.json");

    write_evidence(&first_evidence, record());

    let mut changed = record();
    changed["intent_fingerprint"] = json!("1".repeat(64));
    write_evidence(&second_evidence, changed);

    let first = approve(draft(&first_evidence));
    let second = approve(draft(&second_evidence));

    assert_ne!(first.plan().digest(), second.plan().digest());

    drop(claim_once(&scratch.0, first, 2_200).unwrap());

    assert!(claim_once(&scratch.0, second, 2_300).is_err());
}

#[test]
fn uncertain_outcome_is_retained_without_releasing_claim() {
    let scratch = Scratch::new();
    let evidence = scratch.0.join("preview.json");
    write_evidence(&evidence, record());

    let approved = approve(draft(&evidence));

    let permit = claim_once(&scratch.0, approved.clone(), 2_200).unwrap();

    let outcome = permit
        .record_outcome(
            SubmissionOutcome::Uncertain(UncertainReason::TransportFailure),
            2_300,
        )
        .unwrap();

    let stored: Value = serde_json::from_slice(&fs::read(outcome).unwrap()).unwrap();

    assert_eq!(stored["outcome"]["kind"], "uncertain");
    assert!(claim_once(&scratch.0, approved, 2_400).is_err());
}
