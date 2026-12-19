//! End-to-end offline timeout recovery.
//!
//! Usage: recovery_demo NEW_DIRECTORY
//! No Coinbase credentials or network connections are used.

use std::error::Error;
use std::fs;
use std::path::Path;

use pauli_coinbase::submission::{SubmissionOutcome, UncertainReason};

use pauli_submit::account_lock::PortfolioLease;

use pauli_submit::admission::{check_new_attempt, inspect_portfolio};

use pauli_submit::approval::ApprovedPlan;

use pauli_submit::completion::{record_completion, recover_completion, terminal_directory};

use pauli_submit::evidence::VenueEvidence;

use pauli_submit::execution::{Clock, ExecutionDisposition, execute_once};

use pauli_submit::final_checks::FinalValidator;
use pauli_submit::guard::claim_once;

use pauli_submit::inspection::{AttemptState, inspect_attempt};

use pauli_submit::monitor::AcceptedClaim;
use pauli_submit::plan::{PlanDraft, PlanMode};

use pauli_submit::resolution::{
    OfflineResolutionEvidence, OrderPage, record_offline_resolution, recover_resolution,
    resolution_path,
};

use pauli_submit::settlement::{SettlementUnits, publish_terminal};

use pauli_submit::transport::{HttpReply, SubmissionTransport, TransportFailure, TransportMode};

use pauli_submit::SubmitError;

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

        assert_eq!(approved.plan().mode(), PlanMode::OfflineOnly,);

        approved.validate(now_ms)
    }
}

#[derive(Default)]
struct TimeoutTransport {
    calls: usize,
}

impl SubmissionTransport for TimeoutTransport {
    fn mode(&self) -> TransportMode {
        TransportMode::Simulator
    }

    fn submit_once(&mut self, _: &Value) -> Result<HttpReply, TransportFailure> {
        self.calls += 1;

        Err(TransportFailure::Timeout)
    }
}

fn fixture_approval(directory: &Path, client_id: &str) -> Result<ApprovedPlan, Box<dyn Error>> {
    let mut record: Value = serde_json::from_str(include_str!("../fixtures/preview-record.json"))?;

    record["order_payload"]["client_order_id"] = json!(client_id);

    let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&record)?),);

    let preview = directory.join(format!("{client_id}.preview.json"));

    fs::write(
        &preview,
        serde_json::to_vec_pretty(&json!({
            "version": 1,
            "sha256": digest,
            "record": record
        }))?,
    )?;

    let draft =
        PlanDraft::from_preview_evidence(&preview, PlanMode::OfflineOnly, 2_000, 10_000, 5_000)?;

    let confirmation = draft.confirmation_text();

    Ok(ApprovedPlan::approve(
        draft,
        "offline-demo",
        &confirmation,
        2_100,
    )?)
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.len() != 1 {
        return Err("expected NEW_DIRECTORY".into());
    }

    let directory = Path::new(&args[0]);

    fs::create_dir(directory)?;

    let claims = directory.join("claims");
    let locks = directory.join("locks");

    fs::create_dir(&claims)?;
    fs::create_dir(&locks)?;

    let approved = fixture_approval(directory, "demo-client-1")?;

    let next = fixture_approval(directory, "demo-client-2")?;

    let portfolio = approved.plan().portfolio_id().to_owned();

    let lease = PortfolioLease::acquire(&locks, &portfolio)?;

    check_new_attempt(&claims, &lease, &approved)?;

    let permit = claim_once(&claims, approved.clone(), 2_200)?;

    let attempt = permit.attempt_path().to_owned();

    let mut transport = TimeoutTransport::default();

    let receipt = execute_once(
        permit,
        &mut transport,
        &mut DemoValidator,
        &mut DemoClock(2_200),
    );

    assert_eq!(transport.calls, 1);

    assert!(matches!(
        receipt.disposition,
        ExecutionDisposition::Attempted(SubmissionOutcome::Uncertain(
            UncertainReason::TransportFailure
        ))
    ));

    let outcome_path = receipt.outcome_record?;

    let original_outcome = fs::read(&outcome_path)?;

    assert_eq!(
        inspect_attempt(&attempt)?.state,
        AttemptState::UncertainRecorded,
    );

    assert!(check_new_attempt(&claims, &lease, &next,).is_err());

    assert!(AcceptedClaim::load(&attempt).is_err());

    println!("Simulated timeout: retained");

    println!("Distinct order blocked before recovery: true");

    // Simulate process restart; reacquire ownership from disk.
    drop(lease);

    let lease = PortfolioLease::acquire(&locks, &portfolio)?;

    let raw: Value = serde_json::from_str(include_str!("../fixtures/terminal-evidence.json"))?;

    let resolution = OfflineResolutionEvidence {
        portfolio_id: portfolio.clone(),
        started_at_ms: 100_000,
        finished_at_ms: 100_100,

        pages: vec![OrderPage {
            requested_cursor: None,

            response: json!({
                "has_next": false,
                "orders": [
                    raw["order"]["order"].clone()
                ]
            }),
        }],

        lookup: raw["order"].clone(),
    };

    let identity = record_offline_resolution(&attempt, &lease, &resolution)?;

    assert_eq!(recover_resolution(&attempt, &lease)?, identity,);

    let target = AcceptedClaim::load(&attempt)?;

    assert!(target.is_recovered());

    assert_eq!(target.venue_order_id(), identity.venue_order_id,);

    assert!(check_new_attempt(&claims, &lease, &next,).is_err());

    println!("Recovered venue ID: {}", identity.venue_order_id,);

    println!("Distinct order blocked after identity recovery: true");

    let evidence = VenueEvidence::offline(
        &target,
        100_200,
        100_300,
        raw["order"].clone(),
        raw["pages"]
            .as_array()
            .ok_or("missing fixture pages")?
            .clone(),
        raw["order"].clone(),
    )?;

    let audit = publish_terminal(
        &target,
        &evidence,
        &SettlementUnits::from_claim(&target)?,
        terminal_directory(&target),
    )?;

    assert!(audit.terminal_ready);

    assert!(check_new_attempt(&claims, &lease, &next,).is_err());

    // record_completion acquires its own portfolio lease.
    drop(lease);

    let completed = record_completion(&target, &locks, 100_400)?;

    assert_eq!(completed, audit);

    assert_eq!(recover_completion(&target)?, completed,);

    let lease = PortfolioLease::acquire(&locks, &portfolio)?;

    let report = inspect_portfolio(&claims, &lease, PlanMode::OfflineOnly)?;

    assert!(report.is_clear());

    check_new_attempt(&claims, &lease, &next)?;

    assert!(check_new_attempt(&claims, &lease, &approved,).is_err());

    assert!(claim_once(&claims, approved, 2_600,).is_err());

    assert_eq!(fs::read(&outcome_path)?, original_outcome,);

    assert_eq!(transport.calls, 1);

    println!("Attempt: {}", attempt.display(),);

    println!("Resolution: {}", resolution_path(&attempt).display(),);

    println!("Venue status: {}", completed.venue_status,);

    println!("Recovered filled lots: {}", completed.recovered_filled_lots,);

    println!("Unique executions: {}", completed.unique_fills,);

    println!("Simulated submission calls: {}", transport.calls,);

    println!("Original uncertain outcome preserved: true");

    println!("Same client ID rejected: true");

    println!("Distinct client ID locally eligible: true");

    println!("No second submission, no Coinbase requests.");

    Ok(())
}
