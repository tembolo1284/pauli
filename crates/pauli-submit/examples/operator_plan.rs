//! Operator planning demonstration.
//!
//! Offline:
//! cargo run -p pauli-submit --example operator_plan -- --demo NEW_DIR
//!
//! Prepare a supervised approval from fresh, passing preview evidence:
//! cargo run -p pauli-submit --example operator_plan -- \
//!     --approve EVIDENCE_FILE NEW_APPROVAL_FILE OPERATOR_LABEL
//!
//! Neither mode transmits an order.

use std::error::Error;
use std::fs;
use std::io::{self, Write};
use std::path::Path;

use pauli_coinbase::submission::{SubmissionOutcome, UncertainReason};
use pauli_submit::approval::ApprovedPlan;
use pauli_submit::guard::claim_once;
use pauli_submit::now_millis;
use pauli_submit::plan::{PlanDraft, PlanMode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();

    match arguments.as_slice() {
        [mode, directory] if mode == "--demo" => demo(Path::new(directory)),

        [mode, evidence, output, operator] if mode == "--approve" => {
            let plan = PlanDraft::from_preview_evidence(
                evidence,
                PlanMode::SupervisedLive,
                now_millis()?,
                60_000,
                30_000,
            )?;

            println!("Product: {}", plan.product_id());
            println!("Client order ID: {}", plan.client_order_id());
            println!("{}", serde_json::to_string_pretty(plan.payload())?);
            println!("Expires at Unix milliseconds: {}", plan.expires_at_ms());
            println!("Type this exact confirmation:");
            println!("{}", plan.confirmation_text());

            print!("Confirmation: ");
            io::stdout().flush()?;

            let mut confirmation = String::new();
            io::stdin().read_line(&mut confirmation)?;

            let approved =
                ApprovedPlan::approve(plan, operator, confirmation.trim_end(), now_millis()?)?;

            approved.save_new(output)?;

            println!("Approved plan saved. No order transmitted.");
            Ok(())
        }

        _ => Err("use --demo NEW_DIR or \
             --approve EVIDENCE_FILE NEW_APPROVAL_FILE OPERATOR_LABEL"
            .into()),
    }
}

fn demo(directory: &Path) -> Result<(), Box<dyn Error>> {
    fs::create_dir(directory)?;

    let record: Value = serde_json::from_str(include_str!("../fixtures/preview-record.json"))?;

    let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&record)?));

    let evidence = directory.join("preview.json");

    fs::write(
        &evidence,
        serde_json::to_vec_pretty(&json!({
            "version": 1,
            "sha256": digest,
            "record": record
        }))?,
    )?;

    let plan =
        PlanDraft::from_preview_evidence(&evidence, PlanMode::OfflineOnly, 2_000, 10_000, 5_000)?;

    let confirmation = plan.confirmation_text();

    // Programmatic confirmation is used only for this offline fixture.
    let approved = ApprovedPlan::approve(plan, "offline-demo", &confirmation, 2_100)?;

    let approval_path = directory.join("approved.json");
    approved.save_new(&approval_path)?;

    let loaded = ApprovedPlan::load(&approval_path, 2_200)?;
    println!("Approved plan recovered: mode={:?}", loaded.plan().mode());

    let permit = claim_once(directory, loaded, 2_200)?;
    println!("One-send claim persisted");

    let second = ApprovedPlan::load(&approval_path, 2_300)?;

    println!(
        "Second claim rejected={}",
        claim_once(directory, second, 2_300).is_err(),
    );

    permit.record_outcome(
        SubmissionOutcome::Uncertain(UncertainReason::TransportFailure),
        2_400,
    )?;

    println!("Simulated uncertain outcome retained");
    println!("Offline demonstration complete; no order transmitted.");

    Ok(())
}
