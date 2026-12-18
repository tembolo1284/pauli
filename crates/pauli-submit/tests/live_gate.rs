#![cfg(feature = "live-trading")]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use pauli_submit::approval::ApprovedPlan;
use pauli_submit::guard::claim_once;
use pauli_submit::live::execute_live_once;
use pauli_submit::now_millis;
use pauli_submit::plan::{PlanDraft, PlanMode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        loop {
            let number = NEXT_ID.fetch_add(1, Ordering::Relaxed);

            let path = std::env::temp_dir()
                .join(format!("pauli-live-gate-{}-{number}", std::process::id()));

            match fs::create_dir(&path) {
                Ok(()) => return Self(path),

                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    continue;
                }

                Err(error) => {
                    panic!("cannot create test directory: {error}");
                }
            }
        }
    }

    fn approved(&self, mode: PlanMode) -> ApprovedPlan {
        let record: Value =
            serde_json::from_str(include_str!("../fixtures/preview-record.json")).unwrap();

        let hash = format!("{:x}", Sha256::digest(serde_json::to_vec(&record).unwrap()));

        let path = self.0.join("preview.json");

        fs::write(
            &path,
            serde_json::to_vec(&json!({
                "version": 1,
                "sha256": hash,
                "record": record
            }))
            .unwrap(),
        )
        .unwrap();

        let draft = PlanDraft::from_preview_evidence(path, mode, 2_000, 10_000, 5_000).unwrap();

        let confirmation = draft.confirmation_text();

        ApprovedPlan::approve(draft, "test-operator", &confirmation, 2_100).unwrap()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn offline_plan_is_rejected_before_credentials_or_network() {
    let scratch = Scratch::new();

    let error = execute_live_once(
        scratch.approved(PlanMode::OfflineOnly),
        scratch.0.join("missing.env"),
        scratch.0.join("missing-claims"),
        scratch.0.join("missing-locks"),
    )
    .unwrap_err();

    assert!(error.to_string().contains("OfflineOnly"));
}

#[test]
fn expired_live_plan_is_rejected_before_credentials_or_network() {
    let scratch = Scratch::new();

    let error = execute_live_once(
        scratch.approved(PlanMode::SupervisedLive),
        scratch.0.join("missing.env"),
        scratch.0.join("missing-claims"),
        scratch.0.join("missing-locks"),
    )
    .unwrap_err();

    assert!(error.to_string().contains("plan is not currently valid"));
}

#[test]
fn unresolved_claim_blocks_live_entry_before_credentials() {
    let scratch = Scratch::new();

    drop(
        claim_once(
            &scratch.0,
            scratch.approved(PlanMode::SupervisedLive),
            2_200,
        )
        .unwrap(),
    );

    let now = now_millis().unwrap();

    let mut record: Value =
        serde_json::from_str(include_str!("../fixtures/preview-record.json")).unwrap();

    record["order_payload"]["client_order_id"] = json!("new-live-client");

    record["recorded_at_ms"] = json!(now);

    for field in ["venue_time_ms", "requested_at_ms", "received_at_ms"] {
        record["book"][field] = json!(now);
    }

    let path = scratch.0.join("fresh.json");

    let hash = format!("{:x}", Sha256::digest(serde_json::to_vec(&record).unwrap()));

    fs::write(
        &path,
        serde_json::to_vec(&json!({
            "version": 1,
            "sha256": hash,
            "record": record
        }))
        .unwrap(),
    )
    .unwrap();

    let draft =
        PlanDraft::from_preview_evidence(path, PlanMode::SupervisedLive, now, 30_000, 30_000)
            .unwrap();

    let confirmation = draft.confirmation_text();

    let approved = ApprovedPlan::approve(draft, "test-operator", &confirmation, now).unwrap();

    let error = execute_live_once(
        approved,
        scratch.0.join("missing.env"),
        &scratch.0,
        &scratch.0,
    )
    .unwrap_err();

    assert!(
        error
            .to_string()
            .contains("another portfolio attempt blocks admission"),
        "{error}"
    );
}
