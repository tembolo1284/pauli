use std::num::NonZeroU64;

use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};
use pauli_intent::approval::RiskApproval;
use pauli_intent::context::{PreflightContext, PreflightPolicy};
use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::intent::OrderIntent;
use pauli_intent::preflight::{PreflightDecision, RejectionCode, evaluate_preflight};
use pauli_intent::preparation::ExecutionLimits;

fn evaluate(available: &str) -> PreflightDecision {
    let mut context: PreflightContext =
        serde_json::from_str(include_str!("../fixtures/preflight.json")).unwrap();

    context.balances[0].available = available.to_owned();

    let instrument = InstrumentId::new("CRYPTO:SPOT:BTC:USD").unwrap();

    let spec = InstrumentSpec::new(
        instrument.clone(),
        "BTC-USD",
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 8).unwrap(),
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 2).unwrap(),
        Quantity::new(1).unwrap(),
    )
    .unwrap();

    let intent = OrderIntent::new(
        ExecutionIdentity::new("proposal-1", "spot-leg", &context.binding.portfolio_id).unwrap(),
        NewOrder::new(
            ClientOrderId::new("client-1").unwrap(),
            instrument,
            Side::Buy,
            Quantity::new(10_000).unwrap(),
            OrderKind::Limit {
                price: PriceTicks::new(9_000_000).unwrap(),
            },
            TimeInForce::GoodTillCancelled,
        ),
        spec,
        true,
    )
    .unwrap();

    let approval = RiskApproval::from_trusted_service(
        ClientOrderId::new("approval-1").unwrap(),
        intent.fingerprint(),
        1_000,
        1_060,
    )
    .unwrap();

    let limits = ExecutionLimits::new(
        NonZeroU64::new(10_000).unwrap(),
        NonZeroU64::new(1_000).unwrap(),
        2,
    )
    .unwrap();

    evaluate_preflight(
        &intent,
        &approval,
        &limits,
        &context,
        PreflightPolicy {
            max_snapshot_age_seconds: 30,
            fee_buffer_basis_points: 100,
        },
        1_010,
    )
    .unwrap()
}

#[test]
fn insufficient_balance_has_structured_amounts() {
    match evaluate("0") {
        PreflightDecision::Rejected(rejection) => {
            assert_eq!(rejection.code, RejectionCode::InsufficientQuoteBalance);
            assert_eq!(rejection.currency, "USD");
            assert_eq!(rejection.required_with_buffer, "9.09");
            assert_eq!(rejection.available_balance, "0");
        }
        PreflightDecision::Passed(_) => panic!("unexpected pass"),
    }
}

#[test]
fn exact_required_balance_passes() {
    match evaluate("9.09") {
        PreflightDecision::Passed(assessment) => {
            assert_eq!(assessment.required_with_buffer, "9.09");
            assert_eq!(assessment.available_balance, "9.09");
        }
        PreflightDecision::Rejected(_) => panic!("unexpected rejection"),
    }
}
