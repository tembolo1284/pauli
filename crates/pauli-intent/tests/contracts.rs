use std::num::NonZeroU64;

use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};
use pauli_intent::approval::RiskApproval;
use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::intent::OrderIntent;

const PORTFOLIO: &str = "11111111-1111-1111-1111-111111111111";

fn intent(leg: &str, lots: u64, post_only: bool) -> OrderIntent {
    let instrument = InstrumentId::new("CRYPTO:SPOT:BTC:USD").unwrap();

    let spec = InstrumentSpec::new(
        instrument.clone(),
        "BTC-USD",
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 8).unwrap(),
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 2).unwrap(),
        Quantity::new(1).unwrap(),
    )
    .unwrap();

    OrderIntent::new(
        ExecutionIdentity::new("proposal-1", leg, PORTFOLIO).unwrap(),
        NewOrder::new(
            ClientOrderId::new("client-1").unwrap(),
            instrument,
            Side::Buy,
            Quantity::new(lots).unwrap(),
            OrderKind::Limit {
                price: PriceTicks::new(9_000_000).unwrap(),
            },
            TimeInForce::GoodTillCancelled,
        ),
        spec,
        post_only,
    )
    .unwrap()
}

fn approval(intent: &OrderIntent) -> RiskApproval {
    RiskApproval::from_trusted_service(
        ClientOrderId::new("approval-1").unwrap(),
        intent.fingerprint(),
        1_000,
        1_060,
    )
    .unwrap()
}

#[test]
fn identical_intents_have_identical_fingerprints() {
    assert_eq!(
        intent("spot-leg", 1_000, false).fingerprint(),
        intent("spot-leg", 1_000, false).fingerprint()
    );
}

#[test]
fn quantity_leg_and_post_only_changes_invalidate_approval() {
    let original = intent("spot-leg", 1_000, false);
    let approval = approval(&original);

    for changed in [
        intent("spot-leg", 1_001, false),
        intent("hedge-leg", 1_000, false),
        intent("spot-leg", 1_000, true),
    ] {
        assert!(approval.validate(&changed, 1_010).is_err());
    }
}

#[test]
fn approval_time_boundaries_are_enforced() {
    let intent = intent("spot-leg", 1_000, false);
    let approval = approval(&intent);

    assert!(approval.validate(&intent, 999).is_err());
    assert!(approval.validate(&intent, 1_000).is_ok());
    assert!(approval.validate(&intent, 1_059).is_ok());
    assert!(approval.validate(&intent, 1_060).is_err());
}

#[test]
fn invalid_approval_lifetimes_are_rejected() {
    let intent = intent("spot-leg", 1_000, false);

    for expires_at in [999, 1_000, 1_301] {
        assert!(
            RiskApproval::from_trusted_service(
                ClientOrderId::new("approval-1").unwrap(),
                intent.fingerprint(),
                1_000,
                expires_at,
            )
            .is_err()
        );
    }
}

#[test]
fn malformed_portfolio_identity_is_rejected() {
    for portfolio in [
        "",
        "primary",
        "11111111111111111111111111111111",
        "11111111-1111-1111-1111-11111111111z",
    ] {
        assert!(ExecutionIdentity::new("proposal-1", "leg-1", portfolio).is_err());
    }
}
