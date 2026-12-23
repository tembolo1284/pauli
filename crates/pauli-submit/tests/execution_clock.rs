//! Simulated submissions using synthetic UTC samples only.
mod support;

use pauli_coinbase::submission::SubmissionOutcome;
use pauli_submit::SubmitError;
use pauli_submit::execution::{Clock, ExecutionDisposition, ExecutionReceipt, execute_once};
use pauli_submit::guard::claim_once;
use pauli_submit::inspection::{AttemptState, inspect_attempt};
use pauli_submit::transport::{HttpReply, SubmissionTransport, TransportFailure, TransportMode};
use serde_json::{Value, json};
use std::path::PathBuf;

struct Times<'a>(std::slice::Iter<'a, u64>);

impl Clock for Times<'_> {
    fn now_ms(&mut self) -> Result<u64, SubmitError> {
        Ok(*self.0.next().expect("unexpected clock read"))
    }
}

#[derive(Default)]
struct Venue(usize);

impl SubmissionTransport for Venue {
    fn mode(&self) -> TransportMode {
        TransportMode::Simulator
    }

    fn submit_once(&mut self, p: &Value) -> Result<HttpReply, TransportFailure> {
        self.0 += 1;
        Ok(HttpReply {
            status: 200,
            body: serde_json::to_vec(&json!({
                "success":true,
                "success_response":{
                    "order_id":"venue-order-1", "client_order_id":p["client_order_id"],
                    "product_id":p["product_id"], "side":p["side"]
                }
            }))
            .unwrap(),
        })
    }
}

fn run(s: &support::Scratch, times: &[u64]) -> (PathBuf, usize, ExecutionReceipt) {
    let plan = support::approved(&s.0);
    let permit = claim_once(&s.0, plan.clone(), 2200).unwrap();
    let path = permit.attempt_path().to_owned();
    let mut venue = Venue::default();
    let receipt = execute_once(
        permit,
        &mut venue,
        &mut support::validator(),
        &mut Times(times.iter()),
    );
    assert!(claim_once(&s.0, plan, 2900).is_err());
    (path, venue.0, receipt)
}

#[test]
fn rollback_after_marker_vetoes_transport() {
    let s = support::Scratch::new();
    let (path, calls, receipt) = run(&s, &[2400, 2300, 2600]);
    assert_eq!(calls, 0);
    assert!(matches!(
        receipt.disposition,
        ExecutionDisposition::NotSentThisRun { .. }
    ));
    assert!(receipt.outcome_record.is_err());
    assert_eq!(
        inspect_attempt(path).unwrap().state,
        AttemptState::SendStartedOutcomeMissing
    );
}

#[test]
fn rollback_after_response_keeps_attempt_recoverable() {
    for t in [2100, 2300, 2450] {
        let s = support::Scratch::new();
        let (path, calls, receipt) = run(&s, &[2400, 2500, t]);
        assert_eq!(calls, 1);
        assert!(matches!(
            receipt.disposition,
            ExecutionDisposition::Attempted(SubmissionOutcome::Accepted(_))
        ));
        assert_eq!(
            inspect_attempt(&path).unwrap().state,
            AttemptState::SendStartedOutcomeMissing
        );
        assert!(receipt.outcome_record.is_err());
        assert!(!path.with_extension("outcome.json").exists());
    }
}

#[test]
fn equal_times_and_late_responses_remain_recordable() {
    for t in [2400, 9000] {
        let s = support::Scratch::new();
        let (path, calls, receipt) = run(&s, &[2400, 2400, t]);
        assert_eq!(calls, 1);
        assert!(receipt.outcome_record.is_ok());
        assert_eq!(
            inspect_attempt(path).unwrap().state,
            AttemptState::AcceptedRecorded
        );
    }
}

#[cfg(feature = "live-trading")]
#[allow(dead_code)]
#[path = "../examples/pilot_session.rs"]
mod session;

#[cfg(feature = "live-trading")]
#[test]
fn diagnostic_is_exclusive_and_cannot_replace_acceptance() {
    use session::pilot_session_support::{dispatch::diagnostic, files};
    let s = support::Scratch::new();
    let (path, calls, receipt) = run(&s, &[2400, 2500, 2300]);
    assert_eq!(calls, 1);
    let a = inspect_attempt(&path).unwrap();
    let error = receipt.outcome_record.unwrap_err();
    let dir = s.0.join("wallet");
    std::fs::create_dir(&dir).unwrap();
    let save = || {
        diagnostic::save(
            &dir,
            &a.plan_digest,
            &a.client_order_id,
            &receipt.disposition,
            &error,
        )
    };
    save().unwrap();
    assert!(save().is_err());
    let d = files::load(&dir, "response-review.json").unwrap();
    assert_eq!(d["observed"]["venue_order_id"], "venue-order-1");
    assert_eq!(d["plan_digest"], a.plan_digest);
    assert_eq!(d["resend_authorized"], false);
    assert!(pauli_submit::monitor::AcceptedClaim::load(&path).is_err());
}

#[test]
fn positive_identity_can_be_recovered_after_clock_failure() {
    use pauli_submit::account_lock::PortfolioLease;
    use pauli_submit::monitor::AcceptedClaim;
    use pauli_submit::resolution::{
        OrderPage, ResolutionEvidence, record_offline_resolution, recover_offline_resolution,
    };
    let s = support::Scratch::new();
    let (path, calls, receipt) = run(&s, &[2400, 2500, 2300]);
    assert_eq!(calls, 1);
    assert!(receipt.outcome_record.is_err());
    let portfolio = inspect_attempt(&path).unwrap().portfolio_id;
    let fixture: Value =
        serde_json::from_str(include_str!("../fixtures/terminal-evidence.json")).unwrap();
    let evidence = ResolutionEvidence {
        portfolio_id: portfolio.clone(),
        started_at_ms: 100_000,
        finished_at_ms: 100_100,
        pages: vec![OrderPage {
            requested_cursor: None,
            response: json!({"has_next":false, "orders":[fixture["order"]["order"]]}),
        }],
        lookup: fixture["order"].clone(),
    };
    let lease = PortfolioLease::acquire(&s.0, &portfolio).unwrap();
    let id = record_offline_resolution(&path, &lease, &evidence).unwrap();
    drop(lease);
    let reopened = PortfolioLease::acquire(&s.0, &portfolio).unwrap();
    assert_eq!(recover_offline_resolution(&path, &reopened).unwrap(), id);
    assert_eq!(
        AcceptedClaim::load(&path).unwrap().venue_order_id(),
        "venue-order-1"
    );
    assert!(!path.with_extension("outcome.json").exists());
}
