mod support;

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};

use pauli_coinbase::submission::{AcceptedOrder, SubmissionOutcome};
use pauli_core::{ClientOrderId, Side};
use pauli_submit::SubmitError;
use pauli_submit::cancel::{
    CancelApproval, CancelOutcome, CancelTransport, CancelUncertainty, classify_cancel_reply,
    execute_cancel_once,
};
use pauli_submit::execution::{Clock, execute_once};
use pauli_submit::guard::claim_once;
use pauli_submit::monitor::{AcceptedClaim, OrderState, assess_order};
use pauli_submit::transport::{HttpReply, SubmissionTransport, TransportFailure, TransportMode};
use serde_json::{Value, json};

const PORTFOLIO: &str = "11111111-1111-1111-1111-111111111111";

fn fixture(name: &str) -> Value {
    let value: Value =
        serde_json::from_str(include_str!("../fixtures/monitor-cancel.json")).unwrap();
    value[name].clone()
}

struct TestClock(VecDeque<u64>, u64);

impl TestClock {
    fn new(times: &[u64]) -> Self {
        Self(times.iter().copied().collect(), *times.last().unwrap())
    }
}

impl Clock for TestClock {
    fn now_ms(&mut self) -> Result<u64, SubmitError> {
        if let Some(time) = self.0.pop_front() {
            self.1 = time;
        }
        Ok(self.1)
    }
}

struct SubmitSimulator;

impl SubmissionTransport for SubmitSimulator {
    fn mode(&self) -> TransportMode {
        TransportMode::Simulator
    }

    fn submit_once(&mut self, payload: &Value) -> Result<HttpReply, TransportFailure> {
        Ok(reply(json!({
            "success": true,
            "success_response": {
                "order_id": "venue-order-1",
                "client_order_id": payload["client_order_id"],
                "product_id": payload["product_id"],
                "side": payload["side"]
            }
        })))
    }
}

fn accepted(directory: &Path) -> AcceptedClaim {
    let permit = claim_once(directory, support::approved(directory), 2_200).unwrap();
    let path = permit.attempt_path().to_owned();

    let receipt = execute_once(
        permit,
        &mut SubmitSimulator,
        &mut support::validator(),
        &mut TestClock::new(&[2_200, 2_300, 2_400]),
    );

    assert!(receipt.outcome_record.is_ok());
    AcceptedClaim::load(path).unwrap()
}

fn approval(target: &AcceptedClaim) -> CancelApproval {
    CancelApproval::approve(
        target.clone(),
        "test-operator",
        &target.confirmation_text(),
        100_000,
    )
    .unwrap()
}

fn reply(body: Value) -> HttpReply {
    HttpReply {
        status: 200,
        body: serde_json::to_vec(&body).unwrap(),
    }
}

struct Simulator {
    lookup: Value,
    portfolio: String,
    intent_path: PathBuf,
    calls: usize,
    timeout: bool,
    obstruct_outcome: bool,
    mode: TransportMode,
}

impl Simulator {
    fn new(target: &AcceptedClaim) -> Self {
        Self {
            lookup: fixture("lookup"),
            portfolio: PORTFOLIO.to_owned(),
            intent_path: target.path().with_extension("cancel-intent.json"),
            calls: 0,
            timeout: false,
            obstruct_outcome: false,
            mode: TransportMode::Simulator,
        }
    }
}

impl CancelTransport for Simulator {
    fn mode(&self) -> TransportMode {
        self.mode
    }

    fn observe(&mut self, _: &AcceptedClaim) -> Result<(String, Value), SubmitError> {
        Ok((self.portfolio.clone(), self.lookup.clone()))
    }

    fn cancel_once(&mut self, venue_order_id: &str) -> Result<HttpReply, TransportFailure> {
        self.calls += 1;
        let intent: Value = serde_json::from_slice(&fs::read(&self.intent_path).unwrap()).unwrap();
        assert_eq!(intent["request"], json!({"order_ids": [venue_order_id]}));
        assert_eq!(venue_order_id, "venue-order-1");

        if self.obstruct_outcome {
            let filename = self.intent_path.file_name().unwrap().to_str().unwrap();
            let path = self
                .intent_path
                .with_file_name(filename.replace("cancel-intent", "cancel-outcome"));
            fs::create_dir(path).unwrap();
        }

        if self.timeout {
            return Err(TransportFailure::Timeout);
        }
        Ok(reply(fixture("acknowledged")))
    }
}

#[test]
fn historical_monitoring_and_racing_fills() {
    let scratch = support::Scratch::new();
    let target = accepted(&scratch.0);
    // Cancellation authorization is separate; original approval expired at 7000.
    let _ = approval(&target);

    let mut lookup = fixture("lookup");
    let observation = assess_order(&target, PORTFOLIO, &lookup).unwrap();
    assert_eq!(observation.state, OrderState::PartiallyFilled);
    assert_eq!(observation.filled_base_size, "0.005");
    assert!(observation.can_cancel());

    lookup["order"]["pending_cancel"] = json!(true);
    let observation = assess_order(&target, PORTFOLIO, &lookup).unwrap();
    assert_eq!(observation.state, OrderState::CancelPending);
    assert!(!observation.can_cancel());

    lookup["order"]["pending_cancel"] = json!(false);
    lookup["order"]["status"] = json!("CANCELLED");
    lookup["order"]["filled_size"] = json!("0.01");
    let observation = assess_order(&target, PORTFOLIO, &lookup).unwrap();
    assert_eq!(observation.state, OrderState::Cancelled);
    assert!(observation.is_terminal());
    assert_eq!(observation.filled_base_size, "0.01");

    lookup["order"]["status"] = json!("FILLED");
    lookup["order"]["filled_size"] = json!("0.02");
    assert_eq!(
        assess_order(&target, PORTFOLIO, &lookup).unwrap().state,
        OrderState::Filled
    );
}

#[test]
fn mismatches_and_incomplete_evidence_are_rejected() {
    let scratch = support::Scratch::new();
    let target = accepted(&scratch.0);
    assert!(assess_order(&target, "wrong-portfolio", &fixture("lookup")).is_err());

    for (field, value) in [
        ("order_id", json!("wrong-order")),
        ("client_order_id", json!("wrong-client")),
        ("retail_portfolio_id", json!("wrong-portfolio")),
        ("product_id", json!("ETH-USD")),
        ("side", json!("SELL")),
        ("product_type", json!("FUTURE")),
        ("size_in_quote", json!(true)),
        ("filled_size", json!("0.03")),
        ("pending_cancel", Value::Null),
        ("status", json!("FILLED")),
    ] {
        let mut lookup = fixture("lookup");
        lookup["order"][field] = value;
        assert!(
            assess_order(&target, PORTFOLIO, &lookup).is_err(),
            "{field}"
        );
    }

    let mut lookup = fixture("lookup");
    lookup["order"]["order_configuration"]["limit_limit_gtc"]["limit_price"] = json!("100");
    assert!(assess_order(&target, PORTFOLIO, &lookup).is_err());
}

#[test]
fn accepted_record_without_send_marker_is_not_monitorable() {
    let scratch = support::Scratch::new();
    let permit = claim_once(&scratch.0, support::approved(&scratch.0), 2_200).unwrap();
    let path = permit.attempt_path().to_owned();
    permit
        .record_outcome(
            SubmissionOutcome::Accepted(AcceptedOrder {
                venue_order_id: "venue-order-1".to_owned(),
                client_order_id: ClientOrderId::new("demo-client-1").unwrap(),
                product_id: "BTC-USD".to_owned(),
                side: Side::Buy,
            }),
            2_400,
        )
        .unwrap();
    assert!(AcceptedClaim::load(path).is_err());
}

#[test]
fn cancellation_is_once_only_and_acknowledgment_is_not_terminal() {
    let scratch = support::Scratch::new();
    let target = accepted(&scratch.0);
    let mut transport = Simulator::new(&target);

    let receipt = execute_cancel_once(
        approval(&target),
        &scratch.0,
        &mut transport,
        &mut TestClock::new(&[100_000]),
    )
    .unwrap();

    assert_eq!(receipt.outcome, CancelOutcome::Acknowledged);
    assert!(receipt.outcome_record.is_ok());
    assert!(transport.intent_path.is_file());
    assert!(
        !assess_order(&target, PORTFOLIO, &transport.lookup)
            .unwrap()
            .is_terminal()
    );

    assert!(
        execute_cancel_once(
            approval(&target),
            &scratch.0,
            &mut transport,
            &mut TestClock::new(&[100_001]),
        )
        .is_err()
    );
    assert_eq!(transport.calls, 1);
}

#[test]
fn timeout_and_failed_persistence_preserve_the_outcome() {
    let scratch = support::Scratch::new();
    let target = accepted(&scratch.0);
    let mut transport = Simulator::new(&target);
    transport.timeout = true;
    transport.obstruct_outcome = true;

    let receipt = execute_cancel_once(
        approval(&target),
        &scratch.0,
        &mut transport,
        &mut TestClock::new(&[100_000]),
    )
    .unwrap();

    assert_eq!(
        receipt.outcome,
        CancelOutcome::Uncertain(CancelUncertainty::Timeout)
    );
    assert!(receipt.outcome_record.is_err());
    assert!(transport.intent_path.is_file());
    assert!(
        execute_cancel_once(
            approval(&target),
            &scratch.0,
            &mut transport,
            &mut TestClock::new(&[100_001]),
        )
        .is_err()
    );
    assert_eq!(transport.calls, 1);
}

#[test]
fn acknowledged_response_survives_failed_outcome_persistence() {
    let scratch = support::Scratch::new();
    let target = accepted(&scratch.0);
    let mut transport = Simulator::new(&target);
    transport.obstruct_outcome = true;

    let receipt = execute_cancel_once(
        approval(&target),
        &scratch.0,
        &mut transport,
        &mut TestClock::new(&[100_000]),
    )
    .unwrap();

    assert_eq!(receipt.outcome, CancelOutcome::Acknowledged);
    assert!(receipt.outcome_record.is_err());
    assert!(transport.intent_path.is_file());
    assert_eq!(transport.calls, 1);
}

#[test]
fn mode_identity_pending_and_expiry_gate_the_post() {
    let scratch = support::Scratch::new();
    let target = accepted(&scratch.0);
    let mut transport = Simulator::new(&target);

    assert!(CancelApproval::approve(target.clone(), "test", "wrong", 100_000).is_err());

    transport.mode = TransportMode::Live;
    assert!(
        execute_cancel_once(
            approval(&target),
            &scratch.0,
            &mut transport,
            &mut TestClock::new(&[100_000]),
        )
        .is_err()
    );
    transport.mode = TransportMode::Simulator;

    transport.portfolio = "wrong-portfolio".to_owned();
    assert!(
        execute_cancel_once(
            approval(&target),
            &scratch.0,
            &mut transport,
            &mut TestClock::new(&[100_000]),
        )
        .is_err()
    );
    transport.portfolio = PORTFOLIO.to_owned();

    transport.lookup["order"]["pending_cancel"] = json!(true);
    assert!(
        execute_cancel_once(
            approval(&target),
            &scratch.0,
            &mut transport,
            &mut TestClock::new(&[100_000]),
        )
        .is_err()
    );
    transport.lookup = fixture("lookup");

    assert!(
        execute_cancel_once(
            approval(&target),
            &scratch.0,
            &mut transport,
            &mut TestClock::new(&[160_000]),
        )
        .is_err()
    );
    assert_eq!(transport.calls, 0);
    assert!(!transport.intent_path.exists());

    // A clock/observation failure AFTER durable intent still blocks retry.
    assert!(
        execute_cancel_once(
            approval(&target),
            &scratch.0,
            &mut transport,
            &mut TestClock::new(&[100_000, 100_000, 100_000, 160_000]),
        )
        .is_err()
    );
    assert_eq!(transport.calls, 0);
    assert!(transport.intent_path.exists());
}

#[test]
fn cancellation_response_classification_is_conservative() {
    let id = "venue-order-1";
    assert_eq!(
        classify_cancel_reply(id, &reply(fixture("acknowledged"))),
        CancelOutcome::Acknowledged
    );
    assert_eq!(
        classify_cancel_reply(id, &reply(fixture("declined"))),
        CancelOutcome::Declined {
            reason: "UNKNOWN_CANCEL_ORDER".to_owned(),
        }
    );
    assert_eq!(
        classify_cancel_reply("different-id", &reply(fixture("acknowledged"))),
        CancelOutcome::Uncertain(CancelUncertainty::IdentityMismatch)
    );
    assert_eq!(
        classify_cancel_reply(id, &reply(json!({"results": []}))),
        CancelOutcome::Uncertain(CancelUncertainty::InvalidResponse)
    );
    let mut response = reply(fixture("acknowledged"));
    response.status = 503;
    assert_eq!(
        classify_cancel_reply(id, &response),
        CancelOutcome::Uncertain(CancelUncertainty::HttpFailure)
    );
}

#[cfg(feature = "live-trading")]
#[test]
fn offline_claim_is_rejected_before_credentials_or_network() {
    let scratch = support::Scratch::new();
    let target = accepted(&scratch.0);
    let missing = scratch.0.join("missing.env");

    assert!(
        pauli_submit::monitor::monitor_live(&target, &missing)
            .unwrap_err()
            .to_string()
            .contains("OfflineOnly")
    );
    assert!(
        pauli_submit::cancel::cancel_live_once(approval(&target), &missing, &scratch.0)
            .unwrap_err()
            .to_string()
            .contains("OfflineOnly")
    );
}
