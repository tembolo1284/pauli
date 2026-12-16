//! Offline orchestration through a simulated transport.
//!
//! Usage:
//! cargo run -p pauli-submit --example supervised_transport -- NEW_DIR

use std::error::Error;
use std::fs;
use std::path::Path;

use pauli_coinbase::submission::{SubmissionOutcome, UncertainReason};
use pauli_submit::SubmitError;
use pauli_submit::approval::ApprovedPlan;
use pauli_submit::execution::{Clock, execute_once};
use pauli_submit::final_checks::FinalValidator;
use pauli_submit::guard::claim_once;
use pauli_submit::inspection::inspect_attempt;
use pauli_submit::plan::{PlanDraft, PlanMode};
use pauli_submit::transport::{HttpReply, SubmissionTransport, TransportFailure, TransportMode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

struct DemoClock(u64);

impl Clock for DemoClock {
    fn now_ms(&mut self) -> Result<u64, SubmitError> {
        self.0 += 100;
        Ok(self.0)
    }
}

/// Fixture validator only. Production must use authenticated current
/// observations and the concrete snapshot validator.
struct DemoValidator;

impl FinalValidator for DemoValidator {
    fn check(
        &mut self,
        approved: &ApprovedPlan,
        mode: TransportMode,
        now_ms: u64,
    ) -> Result<(), SubmitError> {
        assert_eq!(mode, TransportMode::Simulator);
        assert_eq!(approved.plan().mode(), PlanMode::OfflineOnly);
        approved.validate(now_ms)
    }
}

struct DemoTransport {
    calls: usize,
}

impl SubmissionTransport for DemoTransport {
    fn mode(&self) -> TransportMode {
        TransportMode::Simulator
    }

    fn submit_once(&mut self, payload: &Value) -> Result<HttpReply, TransportFailure> {
        self.calls += 1;

        Ok(HttpReply {
            status: 200,
            body: serde_json::to_vec(&json!({
                "success": true,
                "success_response": {
                    "order_id": "fictional-venue-order-1",
                    "client_order_id": payload["client_order_id"],
                    "product_id": payload["product_id"],
                    "side": payload["side"]
                }
            }))
            .expect("fixture response encodes"),
        })
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();

    if arguments.len() != 1 {
        return Err("provide one new demonstration directory".into());
    }

    let directory = Path::new(&arguments[0]);
    fs::create_dir(directory)?;

    let record: Value = serde_json::from_str(include_str!("../fixtures/preview-record.json"))?;

    let hash = format!("{:x}", Sha256::digest(serde_json::to_vec(&record)?));

    let evidence_path = directory.join("preview.json");

    fs::write(
        &evidence_path,
        serde_json::to_vec(&json!({
            "version": 1,
            "sha256": hash,
            "record": record
        }))?,
    )?;

    let draft = PlanDraft::from_preview_evidence(
        &evidence_path,
        PlanMode::OfflineOnly,
        2_000,
        10_000,
        5_000,
    )?;

    let confirmation = draft.confirmation_text();

    let approved = ApprovedPlan::approve(draft, "offline-demo", &confirmation, 2_100)?;

    let permit = claim_once(directory, approved.clone(), 2_200)?;
    let claim_path = permit.attempt_path().to_owned();

    let mut transport = DemoTransport { calls: 0 };

    let receipt = execute_once(
        permit,
        &mut transport,
        &mut DemoValidator,
        &mut DemoClock(2_200),
    );

    println!("Simulated transport calls: {}", transport.calls);
    println!("Disposition: {:?}", receipt.disposition);
    println!("Outcome persisted: {}", receipt.outcome_record.is_ok());
    println!("Inspection: {:?}", inspect_attempt(&claim_path)?.state);

    println!(
        "Second claim rejected: {}",
        claim_once(directory, approved, 2_600).is_err(),
    );

    // Keep the timeout classification visible without making a request.
    let timeout = SubmissionOutcome::Uncertain(UncertainReason::TransportFailure);
    println!("Timeout recovery: {:?}", timeout.recovery_action());

    println!("Offline orchestration complete; no Coinbase order transmitted.");

    Ok(())
}
