use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use pauli_coinbase::submission::SubmissionOutcome;
use pauli_submit::SubmitError;
use pauli_submit::account_lock::PortfolioLease;
use pauli_submit::admission::{AdmissionState, check_new_attempt, inspect_portfolio};
use pauli_submit::approval::ApprovedPlan;
use pauli_submit::completion::{completion_path, record_completion, terminal_directory};
use pauli_submit::evidence::VenueEvidence;
use pauli_submit::execution::{Clock, execute_once};
use pauli_submit::final_checks::FinalValidator;
use pauli_submit::guard::claim_once;
use pauli_submit::monitor::AcceptedClaim;
use pauli_submit::plan::{PlanDraft, PlanMode};
use pauli_submit::settlement::{SettlementUnits, publish_terminal};
use pauli_submit::transport::{HttpReply, SubmissionTransport, TransportFailure, TransportMode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        loop {
            let path = std::env::temp_dir().join(format!(
                "pauli-admission-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));

            match fs::create_dir(&path) {
                Ok(()) => return Self(path),

                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    continue;
                }

                Err(e) => panic!("cannot create scratch: {e}"),
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const PORTFOLIO: &str = "11111111-1111-1111-1111-111111111111";

const OTHER: &str = "22222222-2222-2222-2222-222222222222";

fn approved(root: &Path, id: &str, portfolio: &str, mode: PlanMode) -> ApprovedPlan {
    let mut record: Value =
        serde_json::from_str(include_str!("../fixtures/preview-record.json")).unwrap();

    record["order_payload"]["client_order_id"] = json!(id);

    record["order_payload"]["retail_portfolio_id"] = json!(portfolio);

    let path = root.join(format!("{id}.preview.json"));

    fs::write(
        &path,
        serde_json::to_vec(&json!({
            "version": 1,
            "sha256": format!(
                "{:x}",
                Sha256::digest(
                    serde_json::to_vec(&record).unwrap()
                )
            ),
            "record": record
        }))
        .unwrap(),
    )
    .unwrap();

    let draft = PlanDraft::from_preview_evidence(&path, mode, 2_000, 10_000, 5_000).unwrap();

    let confirmation = draft.confirmation_text();

    ApprovedPlan::approve(draft, "test-operator", &confirmation, 2_100).unwrap()
}

struct DemoClock(u64);

impl Clock for DemoClock {
    fn now_ms(&mut self) -> Result<u64, SubmitError> {
        self.0 += 100;
        Ok(self.0)
    }
}

struct Validator(bool);

impl FinalValidator for Validator {
    fn check(
        &mut self,
        plan: &ApprovedPlan,
        _: TransportMode,
        now: u64,
    ) -> Result<(), SubmitError> {
        if self.0 {
            plan.validate(now)
        } else {
            plan.validate(u64::MAX)
        }
    }
}

struct Simulator;

impl SubmissionTransport for Simulator {
    fn mode(&self) -> TransportMode {
        TransportMode::Simulator
    }

    fn submit_once(&mut self, payload: &Value) -> Result<HttpReply, TransportFailure> {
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
            .unwrap(),
        })
    }
}

fn attempt(root: &Path, id: &str, accepted: bool) -> PathBuf {
    let plan = approved(root, id, PORTFOLIO, PlanMode::OfflineOnly);

    let permit = claim_once(root, plan, 2_200).unwrap();

    let path = permit.attempt_path().to_owned();

    let receipt = execute_once(
        permit,
        &mut Simulator,
        &mut Validator(accepted),
        &mut DemoClock(2_200),
    );

    receipt.outcome_record.unwrap();

    path
}

fn terminal(path: &Path) -> AcceptedClaim {
    let claim = AcceptedClaim::load(path).unwrap();

    let raw: Value =
        serde_json::from_str(include_str!("../fixtures/terminal-evidence.json")).unwrap();

    let evidence = VenueEvidence::offline(
        &claim,
        100_000,
        100_100,
        raw["order"].clone(),
        raw["pages"].as_array().unwrap().clone(),
        raw["order"].clone(),
    )
    .unwrap();

    publish_terminal(
        &claim,
        &evidence,
        &SettlementUnits::from_claim(&claim).unwrap(),
        terminal_directory(&claim),
    )
    .unwrap();

    claim
}

fn next(root: &Path) -> ApprovedPlan {
    approved(root, "next-client", PORTFOLIO, PlanMode::OfflineOnly)
}

#[test]
fn completion_permits_distinct_id_but_never_reuse() {
    let scratch = Scratch::new();
    let root = &scratch.0;

    let claim = terminal(&attempt(root, "demo-client-1", true));

    {
        let lease = PortfolioLease::acquire(root, PORTFOLIO).unwrap();

        assert!(check_new_attempt(root, &lease, &next(root)).is_err());
    }

    record_completion(&claim, root, 100_200).unwrap();

    // A fresh acquisition simulates restart:
    // no in-memory completion cache.
    let lease = PortfolioLease::acquire(root, PORTFOLIO).unwrap();

    let report = inspect_portfolio(root, &lease, PlanMode::OfflineOnly).unwrap();

    assert!(report.is_clear());

    assert_eq!(report.attempts[0].admission, AdmissionState::Completed,);

    check_new_attempt(root, &lease, &next(root)).unwrap();

    let same = approved(root, "demo-client-1", PORTFOLIO, PlanMode::OfflineOnly);

    assert!(check_new_attempt(root, &lease, &same).is_err());

    assert!(claim_once(root, same, 2_600).is_err());

    assert!(claim.path().exists());

    // Simulation completion is not live completion.
    let live = approved(root, "live-client", PORTFOLIO, PlanMode::SupervisedLive);

    assert!(check_new_attempt(root, &lease, &live).is_err());
}

#[test]
fn damaged_completion_or_checkpoint_blocks_admission() {
    let scratch = Scratch::new();
    let root = &scratch.0;

    let claim = terminal(&attempt(root, "demo-client-1", true));

    record_completion(&claim, root, 100_200).unwrap();

    let lease = PortfolioLease::acquire(root, PORTFOLIO).unwrap();

    let record = fs::read(completion_path(&claim)).unwrap();

    fs::write(completion_path(&claim), b"{}").unwrap();

    assert!(check_new_attempt(root, &lease, &next(root)).is_err());

    fs::write(completion_path(&claim), record).unwrap();

    fs::write(
        terminal_directory(&claim).join("checkpoint/journal.bin"),
        b"corrupt",
    )
    .unwrap();

    assert!(check_new_attempt(root, &lease, &next(root)).is_err());
}

#[test]
fn clean_no_send_is_clear_but_extra_evidence_blocks() {
    let scratch = Scratch::new();
    let root = &scratch.0;

    let path = attempt(root, "no-send", false);

    let lease = PortfolioLease::acquire(root, PORTFOLIO).unwrap();

    assert!(
        inspect_portfolio(root, &lease, PlanMode::OfflineOnly,)
            .unwrap()
            .is_clear()
    );

    check_new_attempt(root, &lease, &next(root)).unwrap();

    fs::write(path.with_extension("cancel-intent.json"), b"{}").unwrap();

    assert!(check_new_attempt(root, &lease, &next(root)).is_err());
}

#[test]
fn claim_only_and_uncertain_never_clear() {
    let scratch = Scratch::new();
    let root = &scratch.0;

    let permit = claim_once(
        root,
        approved(root, "first", PORTFOLIO, PlanMode::OfflineOnly),
        2_200,
    )
    .unwrap();

    let lease = PortfolioLease::acquire(root, PORTFOLIO).unwrap();

    assert!(check_new_attempt(root, &lease, &next(root)).is_err());

    permit
        .record_outcome(
            SubmissionOutcome::Uncertain(
                pauli_coinbase::submission::UncertainReason::TransportFailure,
            ),
            2_300,
        )
        .unwrap();

    assert!(check_new_attempt(root, &lease, &next(root)).is_err());
}

#[test]
fn unrelated_portfolio_is_isolated_but_invalid_claim_is_not_ignored() {
    let scratch = Scratch::new();
    let root = &scratch.0;

    let permit = claim_once(
        root,
        approved(root, "other", OTHER, PlanMode::OfflineOnly),
        2_200,
    )
    .unwrap();

    let path = permit.attempt_path().to_owned();

    drop(permit);

    let lease = PortfolioLease::acquire(root, PORTFOLIO).unwrap();

    check_new_attempt(root, &lease, &next(root)).unwrap();

    fs::write(path, b"{}").unwrap();

    assert!(check_new_attempt(root, &lease, &next(root)).is_err());
}

#[test]
fn orphan_outcome_blocks_scan_and_direct_claim() {
    let scratch = Scratch::new();
    let root = &scratch.0;

    let plan = approved(root, "first", PORTFOLIO, PlanMode::OfflineOnly);

    let permit = claim_once(root, plan.clone(), 2_200).unwrap();

    let path = permit.attempt_path().to_owned();

    permit
        .record_outcome(
            SubmissionOutcome::Uncertain(
                pauli_coinbase::submission::UncertainReason::TransportFailure,
            ),
            2_300,
        )
        .unwrap();

    fs::remove_file(&path).unwrap();

    let lease = PortfolioLease::acquire(root, PORTFOLIO).unwrap();

    assert!(check_new_attempt(root, &lease, &next(root)).is_err());

    assert!(claim_once(root, plan, 2_400).is_err());
}

#[test]
fn wrong_lease_blocks_admission() {
    let scratch = Scratch::new();

    let lease = PortfolioLease::acquire(&scratch.0, OTHER).unwrap();

    assert!(check_new_attempt(&scratch.0, &lease, &next(&scratch.0),).is_err());
}

#[cfg(unix)]
#[test]
fn symlink_claim_and_dangling_sibling_fail_closed() {
    use std::os::unix::fs::symlink;

    let scratch = Scratch::new();
    let root = &scratch.0;

    let plan = approved(root, "first", PORTFOLIO, PlanMode::OfflineOnly);

    let permit = claim_once(root, plan.clone(), 2_200).unwrap();

    let path = permit.attempt_path().to_owned();

    drop(permit);

    let moved = root.join("moved.json");

    fs::rename(&path, &moved).unwrap();

    symlink(&moved, &path).unwrap();

    let lease = PortfolioLease::acquire(root, PORTFOLIO).unwrap();

    assert!(check_new_attempt(root, &lease, &next(root)).is_err());

    fs::remove_file(&path).unwrap();

    symlink(root.join("missing"), path.with_extension("started.json")).unwrap();

    assert!(claim_once(root, plan, 2_300).is_err());
}
