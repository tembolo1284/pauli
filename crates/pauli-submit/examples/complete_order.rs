//! Offline execution completion and checkpoint verification.
//!
//! demo NEW_DIRECTORY
//! publish ATTEMPT_FILE EVIDENCE_JSON
//! record ATTEMPT_FILE LOCK_DIR
//! verify ATTEMPT_FILE
//!
//! No command transmits orders or accesses Coinbase credentials.

use std::error::Error;
use std::fs;
use std::path::Path;

use pauli_coinbase::submission::SubmissionOutcome;
use pauli_submit::approval::ApprovedPlan;
use pauli_submit::completion::{
    completion_path, record_completion, recover_completion, terminal_directory,
};
use pauli_submit::evidence::VenueEvidence;
use pauli_submit::execution::{Clock, ExecutionDisposition, execute_once};
use pauli_submit::final_checks::FinalValidator;
use pauli_submit::guard::claim_once;
use pauli_submit::monitor::AcceptedClaim;
use pauli_submit::plan::{PlanDraft, PlanMode};
use pauli_submit::settlement::{SettlementUnits, publish_terminal};
use pauli_submit::transport::{HttpReply, SubmissionTransport, TransportFailure, TransportMode};
use pauli_submit::{SubmitError, now_millis};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

struct DemoClock(u64);

impl Clock for DemoClock {
    fn now_ms(&mut self) -> Result<u64, SubmitError> {
        self.0 += 100;
        Ok(self.0)
    }
}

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

#[derive(Default)]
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
                    "order_id": "venue-order-1",
                    "client_order_id": payload["client_order_id"],
                    "product_id": payload["product_id"],
                    "side": payload["side"]
                }
            }))
            .expect("fictional response encodes"),
        })
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();

    match args.first().map(String::as_str) {
        Some("demo") if args.len() == 2 => {
            demo(Path::new(&args[1]))?;
        }

        Some("publish") if args.len() == 3 => {
            let claim = AcceptedClaim::load(&args[1])?;
            let evidence = VenueEvidence::load(&claim, &args[2])?;
            let units = SettlementUnits::from_claim(&claim)?;
            let directory = terminal_directory(&claim);

            let audit = publish_terminal(&claim, &evidence, &units, &directory)?;

            println!("{audit:#?}");
            println!("Terminal checkpoint: {}", directory.display());
        }

        Some("record") if args.len() == 3 => {
            let claim = AcceptedClaim::load(&args[1])?;

            let audit = record_completion(&claim, &args[2], now_millis()?)?;

            println!("{audit:#?}");
            println!("Completion recorded: {}", completion_path(&claim).display());
        }

        Some("verify") if args.len() == 2 => {
            let claim = AcceptedClaim::load(&args[1])?;
            let audit = recover_completion(&claim)?;

            println!("{audit:#?}");
            println!("Completion verified: {}", completion_path(&claim).display());
        }

        _ => {
            return Err("expected demo NEW_DIRECTORY, \
                 publish ATTEMPT_FILE EVIDENCE_JSON, \
                 record ATTEMPT_FILE LOCK_DIR or verify ATTEMPT_FILE"
                .into());
        }
    }

    println!("Offline operation; no new trading authorization implied.");

    Ok(())
}

fn demo(directory: &Path) -> Result<(), Box<dyn Error>> {
    fs::create_dir(directory)?;

    let claims = directory.join("claims");
    let locks = directory.join("locks");

    fs::create_dir(&claims)?;
    fs::create_dir(&locks)?;

    let record: Value = serde_json::from_str(include_str!("../fixtures/preview-record.json"))?;

    let hash = format!("{:x}", Sha256::digest(serde_json::to_vec(&record)?));

    let preview = directory.join("preview.json");

    fs::write(
        &preview,
        serde_json::to_vec(&json!({
            "version": 1,
            "sha256": hash,
            "record": record
        }))?,
    )?;

    let plan =
        PlanDraft::from_preview_evidence(&preview, PlanMode::OfflineOnly, 2_000, 10_000, 5_000)?;

    let confirmation = plan.confirmation_text();

    let approved = ApprovedPlan::approve(plan, "offline-demo", &confirmation, 2_100)?;

    let permit = claim_once(&claims, approved.clone(), 2_200)?;

    let attempt = permit.attempt_path().to_owned();
    let mut transport = DemoTransport::default();

    let receipt = execute_once(
        permit,
        &mut transport,
        &mut DemoValidator,
        &mut DemoClock(2_200),
    );

    assert_eq!(transport.calls, 1);

    assert!(matches!(
        receipt.disposition,
        ExecutionDisposition::Attempted(SubmissionOutcome::Accepted(_))
    ));

    receipt.outcome_record?;

    let claim = AcceptedClaim::load(&attempt)?;

    assert_eq!(claim.mode(), PlanMode::OfflineOnly);

    let raw: Value = serde_json::from_str(include_str!("../fixtures/terminal-evidence.json"))?;

    // This observation deliberately occurs after
    // the original approval expires.
    let evidence = VenueEvidence::offline(
        &claim,
        100_000,
        100_100,
        raw["order"].clone(),
        raw["pages"]
            .as_array()
            .ok_or("missing fixture pages")?
            .clone(),
        raw["order"].clone(),
    )?;

    evidence.save_new(&claim, directory.join("evidence.json"))?;

    let units = SettlementUnits::from_claim(&claim)?;

    let published = publish_terminal(&claim, &evidence, &units, terminal_directory(&claim))?;

    assert!(published.terminal_ready);

    let recorded = record_completion(&claim, &locks, 100_200)?;

    let recovered = recover_completion(&claim)?;

    assert_eq!(published, recorded);
    assert_eq!(recorded, recovered);
    assert_eq!(recovered.recovered_filled_lots, 1_000_000);

    assert!(claim_once(&claims, approved, 2_600).is_err());

    assert!(record_completion(&claim, &locks, 100_300).is_err());

    assert!(attempt.is_file());

    println!("Simulated submission calls: {}", transport.calls);
    println!("Attempt: {}", attempt.display());
    println!("Venue status: {}", recovered.venue_status);

    println!("Recovered filled lots: {}", recovered.recovered_filled_lots);

    println!("Unique executions: {}", recovered.unique_fills);
    println!("Terminal ready: {}", recovered.terminal_ready);

    println!("Completion: {}", completion_path(&claim).display());

    println!("Completion recovery matched: true");
    println!("Second claim rejected: true");
    println!("Second completion rejected: true");
    println!("Original claim preserved: true");

    Ok(())
}
