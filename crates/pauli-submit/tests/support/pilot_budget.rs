use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use pauli_coinbase::authenticated::OrderPreview;
use pauli_intent::budget::PilotBudget;
use pauli_submit::approval::ApprovedPlan;
use pauli_submit::plan::{PlanDraft, PlanMode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

pub struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new() -> Self {
        loop {
            let number = NEXT_ID.fetch_add(1, Ordering::Relaxed);

            let root = fs::canonicalize(std::env::temp_dir()).expect("resolve test temp dir");
            let path = root.join(format!(
                "pauli-budget-pilot-{}-{number}",
                std::process::id(),
            ));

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

    pub fn claims(&self) -> PathBuf {
        self.0.join("claims")
    }

    pub fn locks(&self) -> PathBuf {
        self.0.join("locks")
    }

    pub fn create_state_directories(&self) {
        fs::create_dir(self.claims()).unwrap();
        fs::create_dir(self.locks()).unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn fixture() -> Value {
    serde_json::from_str(include_str!("../../fixtures/pilot-preview-record.json")).unwrap()
}

pub fn fresh_fixture(now_ms: u64) -> Value {
    let mut record = fixture();

    record["recorded_at_ms"] = json!(now_ms);

    record["book"]["venue_time_ms"] = json!(now_ms);
    record["book"]["requested_at_ms"] = json!(now_ms);
    record["book"]["received_at_ms"] = json!(now_ms);

    record
}

pub fn write_evidence(path: &Path, record: &Value) {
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

pub fn draft(scratch: &Scratch, mode: PlanMode, now_ms: u64, record: &Value) -> PlanDraft {
    let evidence = scratch.0.join("preview.json");

    write_evidence(&evidence, record);

    PlanDraft::from_preview_evidence(evidence, mode, now_ms, 60_000, 30_000).unwrap()
}

pub fn approve(plan: PlanDraft, budget_usd: &str, now_ms: u64) -> ApprovedPlan {
    let budget = PilotBudget::from_usd(budget_usd).unwrap();

    let confirmation = ApprovedPlan::budget_confirmation_text(&plan, budget);

    ApprovedPlan::approve_budgeted(
        plan,
        "fictional-pilot-operator",
        budget,
        &confirmation,
        now_ms,
    )
    .unwrap()
}

pub fn preview() -> OrderPreview {
    serde_json::from_value(fixture()["preview"].clone()).unwrap()
}
