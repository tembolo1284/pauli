use std::num::NonZeroU64;

use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};
use pauli_intent::approval::RiskApproval;
use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::intent::OrderIntent;
use pauli_intent::preparation::{ExecutionLimits, prepare_order};

fn intent(lots: u64, kind: OrderKind, tif: TimeInForce) -> OrderIntent {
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
        ExecutionIdentity::new(
            "proposal-1",
            "spot-leg",
            "11111111-1111-1111-1111-111111111111",
        )
        .unwrap(),
        NewOrder::new(
            ClientOrderId::new("client-1").unwrap(),
            instrument,
            Side::Buy,
            Quantity::new(lots).unwrap(),
            kind,
            tif,
        ),
        spec,
        true,
    )
    .unwrap()
}

fn limit() -> OrderKind {
    OrderKind::Limit {
        price: PriceTicks::new(9_000_000).unwrap(),
    }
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

fn limits(lots: u64, cents: u64) -> ExecutionLimits {
    ExecutionLimits::new(
        NonZeroU64::new(lots).unwrap(),
        NonZeroU64::new(cents).unwrap(),
        2,
    )
    .unwrap()
}

#[test]
fn payload_preserves_exact_decimal_strings_and_identity() {
    let intent = intent(1_000, limit(), TimeInForce::GoodTillCancelled);

    let prepared = prepare_order(&intent, &approval(&intent), &limits(1_000, 90), 1_010).unwrap();

    assert_eq!(prepared.notional_quote_atoms(), 90);

    let payload = serde_json::to_value(prepared.payload()).unwrap();

    assert_eq!(payload["client_order_id"], "client-1");
    assert_eq!(payload["product_id"], "BTC-USD");
    assert_eq!(payload["side"], "BUY");

    let config = &payload["order_configuration"]["limit_limit_gtc"];

    assert_eq!(config["base_size"], "0.00001000");
    assert_eq!(config["limit_price"], "90000.00");
    assert_eq!(config["post_only"], true);
}

#[test]
fn fractional_quote_accounting_units_round_up() {
    let intent = intent(1, limit(), TimeInForce::GoodTillCancelled);

    let prepared = prepare_order(&intent, &approval(&intent), &limits(1, 1), 1_010).unwrap();

    // One satoshi at $90,000 is $0.0009, rounded up to one cent
    // for this configured cap calculation.
    assert_eq!(prepared.notional_quote_atoms(), 1);
}

#[test]
fn quantity_and_notional_caps_are_enforced() {
    let intent = intent(1_000, limit(), TimeInForce::GoodTillCancelled);
    let approval = approval(&intent);

    assert!(prepare_order(&intent, &approval, &limits(999, 100), 1_010).is_err());

    assert!(prepare_order(&intent, &approval, &limits(1_000, 89), 1_010).is_err());
}

#[test]
fn unsupported_order_instructions_are_rejected() {
    for (kind, tif) in [
        (OrderKind::Market, TimeInForce::GoodTillCancelled),
        (limit(), TimeInForce::Day),
        (limit(), TimeInForce::ImmediateOrCancel),
    ] {
        let intent = intent(1_000, kind, tif);

        assert!(prepare_order(&intent, &approval(&intent), &limits(1_000, 100), 1_010,).is_err());
    }
}

#[test]
fn expired_approval_cannot_prepare_a_payload() {
    let intent = intent(1_000, limit(), TimeInForce::GoodTillCancelled);

    assert!(prepare_order(&intent, &approval(&intent), &limits(1_000, 100), 1_060,).is_err());
}
