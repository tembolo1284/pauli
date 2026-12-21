#[allow(dead_code)]
#[path = "support/pilot_budget.rs"]
mod support;

use std::fs;

use pauli_coinbase::submission::{SubmissionOutcome, UncertainReason};
use pauli_submit::SubmitError;
use pauli_submit::approval::ApprovedPlan;
use pauli_submit::execution::{Clock, ExecutionDisposition, execute_once};
use pauli_submit::final_checks::FinalValidator;
use pauli_submit::guard::claim_once;
use pauli_submit::inspection::{AttemptState, inspect_attempt};
use pauli_submit::plan::PlanMode;
use pauli_submit::transport::{HttpReply, SubmissionTransport, TransportFailure, TransportMode};
use serde_json::{Value, json};

use support::{Scratch, approve, draft, fixture, preview};

struct TestClock(u64);

impl Clock for TestClock {
    fn now_ms(&mut self) -> Result<u64, SubmitError> {
        self.0 += 100;

        Ok(self.0)
    }
}

struct CountingTransport {
    calls: usize,
}

impl SubmissionTransport for CountingTransport {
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
                    "order_id": "fictional-budget-venue-order",
                    "client_order_id": payload["client_order_id"],
                    "product_id": payload["product_id"],
                    "side": payload["side"]
                }
            }))
            .unwrap(),
        })
    }
}

struct BudgetValidator {
    checks: usize,
    exceed_on_second_check: bool,
}

impl FinalValidator for BudgetValidator {
    fn check(
        &mut self,
        approved: &ApprovedPlan,
        mode: TransportMode,
        now_ms: u64,
    ) -> Result<(), SubmitError> {
        assert_eq!(mode, TransportMode::Simulator,);

        approved.validate(now_ms)?;

        self.checks += 1;

        let mut current = preview();

        if self.exceed_on_second_check && self.checks == 2 {
            current.order_total = Some("2.03".to_owned());
        }

        let cost = approved
            .budgeted_preview_cost(&current)?
            .expect("fixture has budget");

        cost.check_available("10.00")
    }
}

fn offline_approval(scratch: &Scratch) -> ApprovedPlan {
    approve(
        draft(scratch, PlanMode::OfflineOnly, 2_000, &fixture()),
        "2.02",
        2_000,
    )
}

#[test]
fn durable_claim_preserves_cash_cap() {
    let scratch = Scratch::new();

    let approved = offline_approval(&scratch);

    let permit = claim_once(&scratch.0, approved, 2_100).unwrap();

    let path = permit.attempt_path().to_owned();

    let record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();

    assert_eq!(record["approved_plan"]["cash_budget_cents"], json!(202),);

    let recovered: ApprovedPlan = serde_json::from_value(record["approved_plan"].clone()).unwrap();

    recovered.validate(2_100).unwrap();

    assert_eq!(recovered.cash_budget_cents(), Some(202),);

    drop(permit);

    assert_eq!(
        inspect_attempt(&path).unwrap().state,
        AttemptState::ClaimOnly,
    );
}

#[test]
fn changing_budget_never_releases_client_id() {
    let scratch = Scratch::new();

    let first = offline_approval(&scratch);

    let second = approve(first.plan().clone(), "3.00", 2_100);

    assert_ne!(first.cash_budget_cents(), second.cash_budget_cents(),);

    drop(claim_once(&scratch.0, first, 2_200).unwrap());

    assert!(claim_once(&scratch.0, second, 2_300,).is_err());
}

#[test]
fn historical_claim_remains_inspectable_after_expiry() {
    let scratch = Scratch::new();

    let approved = offline_approval(&scratch);

    let expiry = approved.plan().expires_at_ms();

    let permit = claim_once(&scratch.0, approved, 2_100).unwrap();

    let claim_path = permit.attempt_path().to_owned();

    permit
        .record_outcome(
            SubmissionOutcome::Uncertain(UncertainReason::TransportFailure),
            expiry + 1_000,
        )
        .unwrap();

    assert_eq!(
        inspect_attempt(&claim_path).unwrap().state,
        AttemptState::UncertainRecorded,
    );
}

#[test]
fn modified_claim_cash_cap_blocks_inspection() {
    let scratch = Scratch::new();

    let permit = claim_once(&scratch.0, offline_approval(&scratch), 2_100).unwrap();

    let path = permit.attempt_path().to_owned();

    drop(permit);

    let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();

    record["approved_plan"]["cash_budget_cents"] = json!(203);

    fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();

    assert!(inspect_attempt(&path).is_err());
}

#[test]
fn valid_budget_allows_single_simulated_send() {
    let scratch = Scratch::new();

    let approved = offline_approval(&scratch);

    let permit = claim_once(&scratch.0, approved.clone(), 2_100).unwrap();

    let path = permit.attempt_path().to_owned();

    let mut transport = CountingTransport { calls: 0 };

    let mut validator = BudgetValidator {
        checks: 0,
        exceed_on_second_check: false,
    };

    let receipt = execute_once(
        permit,
        &mut transport,
        &mut validator,
        &mut TestClock(2_100),
    );

    assert_eq!(transport.calls, 1);
    assert_eq!(validator.checks, 2);

    assert!(matches!(
        receipt.disposition,
        ExecutionDisposition::Attempted(SubmissionOutcome::Accepted(_))
    ));

    assert!(receipt.outcome_record.is_ok());

    assert_eq!(
        inspect_attempt(&path).unwrap().state,
        AttemptState::AcceptedRecorded,
    );

    assert!(claim_once(&scratch.0, approved, 2_500,).is_err());
}

#[test]
fn budget_violation_after_send_marker_prevents_transport() {
    let scratch = Scratch::new();

    let approved = offline_approval(&scratch);

    let permit = claim_once(&scratch.0, approved.clone(), 2_100).unwrap();

    let path = permit.attempt_path().to_owned();

    let mut transport = CountingTransport { calls: 0 };

    let mut validator = BudgetValidator {
        checks: 0,
        exceed_on_second_check: true,
    };

    let receipt = execute_once(
        permit,
        &mut transport,
        &mut validator,
        &mut TestClock(2_100),
    );

    assert_eq!(transport.calls, 0);
    assert_eq!(validator.checks, 2);

    assert!(matches!(
        receipt.disposition,
        ExecutionDisposition::NotSentThisRun { .. }
    ));

    assert!(receipt.outcome_record.is_ok());

    let inspection = inspect_attempt(&path).unwrap();

    assert_eq!(inspection.state, AttemptState::NotSentThisRunRecorded,);

    assert!(inspection.started_at_ms.is_some());

    assert!(claim_once(&scratch.0, approved, 2_500,).is_err());
}
