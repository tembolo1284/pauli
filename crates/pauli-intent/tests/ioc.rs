use pauli_core::{ClientOrderId, OrderKind, Side, TimeInForce};

use pauli_intent::IntentError;
use pauli_intent::budget::PilotBudget;
use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::market::MarketPolicy;
use pauli_intent::market::ioc::{BuyPlan, Snapshot};

fn data() -> Snapshot {
    serde_json::from_str(include_str!("../fixtures/btc-ioc.json")).unwrap()
}

fn plan(s: &Snapshot, bps: u16, cap: &str) -> Result<BuyPlan, IntentError> {
    let policy = MarketPolicy {
        max_quote_age_ms: 1000,
        max_round_trip_ms: 500,
        max_future_skew_ms: 100,
        max_spread_basis_points: 10,
    };

    s.plan(1200, policy, PilotBudget::from_usd("25")?, bps, cap)
}

#[test]
fn limits_and_budget() {
    let s = data();

    let p = plan(&s, 2, "46930").unwrap();

    assert_eq!(p.limit_price(), "46927.38");
    assert_eq!(p.sizing().quantity.lots(), 52741);
    assert_eq!(p.sizing().reserved_cents, 2500);

    assert_eq!(p.sizing().limit_notional.to_string(), "24.7499694858");

    assert_eq!(plan(&s, 0, "46930").unwrap().limit_price(), "46918.00");

    assert_eq!(plan(&s, 2, "46919").unwrap().limit_price(), "46919.00");

    assert!(plan(&s, 2, "46917.99").is_err());
    assert!(plan(&s, 2, "46919.001").is_err());
}

#[test]
fn intent_is_immediate_and_taker_eligible() {
    let p = plan(&data(), 2, "46930").unwrap();

    let identity =
        ExecutionIdentity::new("paper", "leg-1", "11111111-1111-1111-1111-111111111111").unwrap();

    let i = p
        .intent(identity, ClientOrderId::new("paper-ioc").unwrap())
        .unwrap();

    assert!(!i.post_only());

    let o = i.order();

    assert_eq!(o.side(), Side::Buy);
    assert_eq!(o.time_in_force(), TimeInForce::ImmediateOrCancel);
    assert_eq!(o.quantity(), p.sizing().quantity);

    assert!(matches!(
        o.kind(),
        OrderKind::Limit { price } if price.ticks() == 4692738
    ));
}

#[test]
fn full_fill_across_levels() {
    let p = plan(&data(), 2, "46930").unwrap();

    let r = p.replay(&[("46918", 10000), ("46920", 50000)]).unwrap();

    assert_eq!((r.filled_lots, r.canceled_lots), (52741, 0));
    assert_eq!(r.gross_usd.to_string(), "24.7458772");
}

#[test]
fn price_boundary_and_empty_book() {
    let p = plan(&data(), 2, "46930").unwrap();

    let r = p
        .replay(&[("46927.38", 10000), ("46927.39", 50000)])
        .unwrap();

    assert_eq!((r.filled_lots, r.canceled_lots), (10000, 42741));
    assert_eq!(r.gross_usd.to_string(), "4.692738");

    let miss = p.replay(&[("46927.39", 60000)]).unwrap();

    assert_eq!(miss, p.replay(&[]).unwrap());
    assert_eq!((miss.filled_lots, miss.canceled_lots), (0, 52741));
    assert!(miss.gross_usd.is_zero());
}

#[test]
fn malformed_depth_is_rejected_even_after_a_fill() {
    let p = plan(&data(), 2, "46930").unwrap();

    for bad in [
        ("46917", 1),
        ("46918.00", 1),
        ("46919", 0),
        ("46919.001", 1),
    ] {
        assert!(p.replay(&[("46918", 60000), bad]).is_err());
    }
}

#[test]
fn rejects_bad_quotes_and_products() {
    let reject = |change: fn(&mut Snapshot)| {
        let mut s = data();
        change(&mut s);

        assert!(plan(&s, 2, "46930").is_err());
    };

    reject(|s| s.book.received_at_ms = 1201);
    reject(|s| s.book.venue_time_ms = 1);
    reject(|s| s.book.product_id = "ETH-USD".into());
    reject(|s| s.book.bid_price = s.book.ask_price.clone());
    reject(|s| s.book.ask_size = "0".into());
    reject(|s| s.book.bid_size = "0.000000001".into());
    reject(|s| s.product.post_only = true);
    reject(|s| s.product.quote_min_size = "25".into());
}

#[test]
fn replay_conserves_lots_and_never_exceeds_limit_cost() {
    let p = plan(&data(), 2, "46930").unwrap();

    let sizing = p.sizing();

    for lots in [1, 1000, 52740, 52741, 52742, u64::MAX] {
        let r = p.replay(&[("46927.38", lots)]).unwrap();

        assert_eq!(r.filled_lots, lots.min(sizing.quantity.lots()));

        assert_eq!(r.filled_lots + r.canceled_lots, sizing.quantity.lots());

        assert!(!r.gross_usd.compare(sizing.limit_notional).unwrap().is_gt());
    }
}
