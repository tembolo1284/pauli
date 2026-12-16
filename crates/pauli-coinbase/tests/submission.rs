use pauli_coinbase::submission::{
    RecoveryAction, SubmissionExpectation, SubmissionOutcome, UncertainReason, classify_response,
};
use pauli_core::{ClientOrderId, Side};
use serde_json::{Value, json};

fn expected() -> SubmissionExpectation {
    SubmissionExpectation::new(
        ClientOrderId::new("client-1").unwrap(),
        "BTC-USD",
        Side::Buy,
    )
    .unwrap()
}

fn fixture() -> Value {
    serde_json::from_str(include_str!("../fixtures/submissions.json")).unwrap()
}

fn classify(value: Value) -> SubmissionOutcome {
    classify_response(&expected(), 200, &serde_json::to_vec(&value).unwrap())
}

#[test]
fn matching_acknowledgment_returns_destination_identity() {
    let outcome = classify(fixture()["accepted"].clone());

    match outcome {
        SubmissionOutcome::Accepted(order) => {
            assert_eq!(order.venue_order_id, "venue-order-1");
            assert_eq!(order.client_order_id.as_str(), "client-1");
            assert_eq!(order.product_id, "BTC-USD");
            assert_eq!(order.side, Side::Buy);
        }
        other => panic!("unexpected outcome: {other:?}"),
    }
}

#[test]
fn explicit_request_decline_is_retained_for_review() {
    let outcome = classify(fixture()["declined"].clone());

    assert_eq!(outcome.recovery_action(), RecoveryAction::ReviewDecline);

    match outcome {
        SubmissionOutcome::Declined(decline) => {
            assert_eq!(decline.code, "FICTIONAL_INSUFFICIENT_FUND");
        }
        other => panic!("unexpected outcome: {other:?}"),
    }
}

#[test]
fn mismatched_acknowledgment_remains_uncertain() {
    for (field, value) in [
        ("client_order_id", "another-client"),
        ("product_id", "ETH-USD"),
        ("side", "SELL"),
    ] {
        let mut response = fixture()["accepted"].clone();
        response["success_response"][field] = json!(value);

        assert_eq!(
            classify(response),
            SubmissionOutcome::Uncertain(UncertainReason::IdentityMismatch)
        );
    }
}

#[test]
fn http_errors_do_not_establish_absence_of_an_order() {
    let accepted = serde_json::to_vec(&fixture()["accepted"]).unwrap();

    for status in [400, 401, 429, 500, 503] {
        assert_eq!(
            classify_response(&expected(), status, &accepted),
            SubmissionOutcome::Uncertain(UncertainReason::HttpFailure)
        );
    }
}

#[test]
fn malformed_or_missing_response_remains_uncertain() {
    for body in [
        b"".as_slice(),
        b"not-json".as_slice(),
        b"{}".as_slice(),
        br#"{"success":true}"#.as_slice(),
    ] {
        assert_eq!(
            classify_response(&expected(), 200, body),
            SubmissionOutcome::Uncertain(UncertainReason::InvalidResponse)
        );
    }
}

#[test]
fn contradictory_response_is_not_accepted() {
    let mut response = fixture()["accepted"].clone();
    response["error_response"] = json!({"error": "SOME_ERROR"});

    assert_eq!(
        classify(response),
        SubmissionOutcome::Uncertain(UncertainReason::InvalidResponse)
    );
}

#[test]
fn duplicate_response_requires_client_id_reconciliation() {
    let outcome = classify(fixture()["duplicate"].clone());

    assert_eq!(
        outcome,
        SubmissionOutcome::Uncertain(UncertainReason::PossibleDuplicate)
    );

    assert_eq!(
        outcome.recovery_action(),
        RecoveryAction::ReconcileByClientId
    );
}

#[test]
fn unknown_failure_is_not_a_definitive_decline() {
    assert_eq!(
        classify(json!({
            "success": false,
            "error_response": {
                "error": "UNKNOWN_FAILURE_REASON"
            }
        })),
        SubmissionOutcome::Uncertain(UncertainReason::UnrecognizedFailure)
    );
}

#[test]
fn oversized_response_is_rejected() {
    assert_eq!(
        classify_response(&expected(), 200, &vec![b'x'; 65_537]),
        SubmissionOutcome::Uncertain(UncertainReason::OversizedResponse)
    );
}

#[test]
fn transport_failure_selects_reconciliation() {
    let outcome = SubmissionOutcome::Uncertain(UncertainReason::TransportFailure);

    assert_eq!(
        outcome.recovery_action(),
        RecoveryAction::ReconcileByClientId
    );
}
