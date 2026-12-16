mod support;

use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;

use pauli_coinbase::submission::{SubmissionOutcome, UncertainReason};
use pauli_submit::SubmitError;
use pauli_submit::execution::{Clock, ExecutionDisposition, execute_once};
use pauli_submit::final_checks::FinalValidator;
use pauli_submit::guard::claim_once;
use pauli_submit::inspection::{AttemptState, inspect_attempt};
use pauli_submit::transport::{HttpReply, SubmissionTransport, TransportFailure, TransportMode};
use serde_json::{Value, json};

struct TestClock {
    values: VecDeque<u64>,
    last: u64,
}

impl TestClock {
    fn new(values: &[u64]) -> Self {
        Self {
            values: values.iter().copied().collect(),
            last: *values.last().unwrap(),
        }
    }
}

impl Clock for TestClock {
    fn now_ms(&mut self) -> Result<u64, SubmitError> {
        if let Some(value) = self.values.pop_front() {
            self.last = value;
        }

        Ok(self.last)
    }
}

struct TestTransport {
    calls: usize,
    timeout: bool,
    outcome_obstruction: Option<PathBuf>,
    mode: TransportMode,
}

impl TestTransport {
    fn accepted() -> Self {
        Self {
            calls: 0,
            timeout: false,
            outcome_obstruction: None,
            mode: TransportMode::Simulator,
        }
    }
}

impl SubmissionTransport for TestTransport {
    fn mode(&self) -> TransportMode {
        self.mode
    }

    fn submit_once(&mut self, payload: &Value) -> Result<HttpReply, TransportFailure> {
        self.calls += 1;

        if let Some(path) = &self.outcome_obstruction {
            fs::create_dir(path).unwrap();
        }

        if self.timeout {
            return Err(TransportFailure::Timeout);
        }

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

#[test]
fn accepted_response_and_outcome_are_retained() {
    let scratch = support::Scratch::new();
    let approved = support::approved(&scratch.0);
    let permit = claim_once(&scratch.0, approved, 2_200).unwrap();
    let claim_path = permit.attempt_path().to_owned();

    let mut transport = TestTransport::accepted();

    let receipt = execute_once(
        permit,
        &mut transport,
        &mut support::validator(),
        &mut TestClock::new(&[2_200, 2_300, 2_400]),
    );

    assert_eq!(transport.calls, 1);
    assert!(matches!(
        receipt.disposition,
        ExecutionDisposition::Attempted(SubmissionOutcome::Accepted(_))
    ));
    assert!(receipt.outcome_record.is_ok());

    assert_eq!(
        inspect_attempt(&claim_path).unwrap().state,
        AttemptState::AcceptedRecorded
    );
}

#[test]
fn timeout_is_not_retried() {
    let scratch = support::Scratch::new();
    let approved = support::approved(&scratch.0);
    let permit = claim_once(&scratch.0, approved.clone(), 2_200).unwrap();

    let mut transport = TestTransport::accepted();
    transport.timeout = true;

    let receipt = execute_once(
        permit,
        &mut transport,
        &mut support::validator(),
        &mut TestClock::new(&[2_200, 2_300, 2_400]),
    );

    assert_eq!(transport.calls, 1);

    assert!(matches!(
        receipt.disposition,
        ExecutionDisposition::Attempted(SubmissionOutcome::Uncertain(
            UncertainReason::TransportFailure
        ))
    ));

    assert!(claim_once(&scratch.0, approved, 2_500).is_err());
}

#[test]
fn insufficient_balance_prevents_transport_call() {
    let scratch = support::Scratch::new();
    let approved = support::approved(&scratch.0);
    let permit = claim_once(&scratch.0, approved, 2_200).unwrap();

    let mut validator = support::validator();
    validator.snapshot.context.balances[0].available = "0".to_owned();

    let mut transport = TestTransport::accepted();

    let receipt = execute_once(
        permit,
        &mut transport,
        &mut validator,
        &mut TestClock::new(&[2_200]),
    );

    assert_eq!(transport.calls, 0);
    assert!(matches!(
        receipt.disposition,
        ExecutionDisposition::NotSentThisRun { .. }
    ));
}

#[test]
fn offline_plan_cannot_use_live_transport() {
    let scratch = support::Scratch::new();
    let approved = support::approved(&scratch.0);
    let permit = claim_once(&scratch.0, approved, 2_200).unwrap();

    let mut transport = TestTransport::accepted();
    transport.mode = TransportMode::Live;

    let receipt = execute_once(
        permit,
        &mut transport,
        &mut support::validator(),
        &mut TestClock::new(&[2_200]),
    );

    assert_eq!(transport.calls, 0);
    assert!(matches!(
        receipt.disposition,
        ExecutionDisposition::NotSentThisRun { .. }
    ));
}

#[test]
fn expiry_after_send_marker_prevents_transport_call() {
    let scratch = support::Scratch::new();
    let approved = support::approved(&scratch.0);
    let permit = claim_once(&scratch.0, approved, 2_200).unwrap();

    let mut transport = TestTransport::accepted();

    let receipt = execute_once(
        permit,
        &mut transport,
        &mut support::validator(),
        &mut TestClock::new(&[2_200, 7_000]),
    );

    assert_eq!(transport.calls, 0);
    assert!(matches!(
        receipt.disposition,
        ExecutionDisposition::NotSentThisRun { .. }
    ));
}

#[test]
fn send_marker_failure_prevents_transport_call() {
    let scratch = support::Scratch::new();
    let approved = support::approved(&scratch.0);
    let permit = claim_once(&scratch.0, approved, 2_200).unwrap();

    fs::create_dir(permit.attempt_path().with_extension("started.json")).unwrap();

    let mut transport = TestTransport::accepted();

    let receipt = execute_once(
        permit,
        &mut transport,
        &mut support::validator(),
        &mut TestClock::new(&[2_200]),
    );

    assert_eq!(transport.calls, 0);
    assert!(matches!(
        receipt.disposition,
        ExecutionDisposition::NotSentThisRun { .. }
    ));
}

#[test]
fn accepted_response_is_not_lost_when_outcome_storage_fails() {
    let scratch = support::Scratch::new();
    let approved = support::approved(&scratch.0);
    let permit = claim_once(&scratch.0, approved, 2_200).unwrap();
    let claim_path = permit.attempt_path().to_owned();

    let mut transport = TestTransport::accepted();
    transport.outcome_obstruction = Some(claim_path.with_extension("outcome.json"));

    let receipt = execute_once(
        permit,
        &mut transport,
        &mut support::validator(),
        &mut TestClock::new(&[2_200, 2_300, 2_400]),
    );

    assert_eq!(transport.calls, 1);
    assert!(matches!(
        receipt.disposition,
        ExecutionDisposition::Attempted(SubmissionOutcome::Accepted(_))
    ));
    assert!(receipt.outcome_record.is_err());
    assert!(claim_path.exists());
    assert!(claim_path.with_extension("started.json").exists());
}

#[test]
fn claim_without_outcome_remains_inspectable() {
    let scratch = support::Scratch::new();
    let approved = support::approved(&scratch.0);
    let permit = claim_once(&scratch.0, approved, 2_200).unwrap();
    let path = permit.attempt_path().to_owned();

    drop(permit);

    assert_eq!(
        inspect_attempt(path).unwrap().state,
        AttemptState::ClaimOnly
    );
}

#[test]
fn final_checks_reject_changed_increments_and_stale_books() {
    let scratch = support::Scratch::new();
    let approved = support::approved(&scratch.0);

    let mut changed = support::validator();
    changed.snapshot.context.product.price_increment = "0.1".to_owned();

    assert!(
        changed
            .check(&approved, TransportMode::Simulator, 2_200)
            .is_err()
    );

    let mut stale = support::validator();
    stale.snapshot.book.venue_time_ms = 0;
    stale.policy.max_book_age_ms = 1_000;

    assert!(
        stale
            .check(&approved, TransportMode::Simulator, 2_200)
            .is_err()
    );
}

#[test]
fn live_final_checks_require_trade_permission() {
    let scratch = support::Scratch::new();
    let approved = support::approved(&scratch.0);

    assert!(
        support::validator()
            .check(&approved, TransportMode::Live, 2_200)
            .is_err()
    );
}
