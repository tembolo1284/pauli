use std::num::NonZeroU64;

use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};
use pauli_intent::approval::RiskApproval;
use pauli_intent::context::{PreflightContext, PreflightPolicy};
use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::intent::OrderIntent;
use pauli_intent::preflight::check_preflight;
use pauli_intent::preparation::ExecutionLimits;

fn context() -> PreflightContext {
    serde_json::from_str(include_str!("../fixtures/preflight.json")).unwrap()
}

fn intent(lots: u64) -> OrderIntent {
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
            OrderKind::Limit {
                price: PriceTicks::new(9_000_000).unwrap(),
            },
            TimeInForce::GoodTillCancelled,
        ),
        spec,
        true,
    )
    .unwrap()
}

fn check(context: &PreflightContext, lots: u64) -> bool {
    let intent = intent(lots);

    let approval = RiskApproval::from_trusted_service(
        ClientOrderId::new("approval-1").unwrap(),
        intent.fingerprint(),
        1_000,
        1_060,
    )
    .unwrap();

    let limits = ExecutionLimits::new(
        NonZeroU64::new(100_000).unwrap(),
        NonZeroU64::new(10_000).unwrap(),
        2,
    )
    .unwrap();

    check_preflight(
        &intent,
        &approval,
        &limits,
        context,
        PreflightPolicy {
            max_snapshot_age_seconds: 30,
            fee_buffer_basis_points: 100,
        },
        1_010,
    )
    .is_ok()
}

#[test]
fn fixture_passes_snapshot_checks_without_trade_permission() {
    let context = context();

    assert!(!context.binding.can_trade);
    assert!(check(&context, 10_000));
}

#[test]
fn minimum_notional_is_enforced() {
    // 1,000 satoshis at $90,000 is $0.90, below the fixture's $1 minimum.
    assert!(!check(&context(), 1_000));
}

#[test]
fn fee_buffer_is_included_in_balance_check() {
    let mut context = context();
    context.balances[0].available = "9.08".to_owned();

    assert!(!check(&context, 10_000));

    context.balances[0].available = "9.09".to_owned();

    assert!(check(&context, 10_000));
}

#[test]
fn stale_and_future_snapshots_are_rejected() {
    let mut stale = context();
    stale.balances_observed_at = 900;
    assert!(!check(&stale, 10_000));

    let mut future = context();
    future.product_observed_at = 1_011;
    assert!(!check(&future, 10_000));
}

#[test]
fn changed_increment_is_rejected() {
    let mut context = context();
    context.product.price_increment = "0.1".to_owned();

    assert!(!check(&context, 10_000));
}

#[test]
fn disabled_and_auction_products_are_rejected() {
    let mut disabled = context();
    disabled.product.trading_disabled = true;
    assert!(!check(&disabled, 10_000));

    let mut auction = context();
    auction.product.auction_mode = true;
    assert!(!check(&auction, 10_000));
}

#[test]
fn portfolio_mismatch_is_rejected() {
    let mut context = context();
    context.binding.portfolio_id = "22222222-2222-2222-2222-222222222222".to_owned();

    assert!(!check(&context, 10_000));
}

#[test]
fn duplicate_quote_balance_is_not_silently_added() {
    let mut context = context();
    context.balances.push(context.balances[0].clone());

    assert!(!check(&context, 10_000));
}

#[test]
fn held_balance_is_not_added_to_available_balance() {
    let mut context = context();
    context.balances[0].available = "1".to_owned();
    context.balances[0].held = "100".to_owned();

    assert!(!check(&context, 10_000));
}

#[test]
fn transfer_permission_is_rejected_by_execution_policy() {
    let mut context = context();
    context.binding.can_transfer = true;

    assert!(!check(&context, 10_000));
}
