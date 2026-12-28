use pauli_intent::{
    budget::{MAX_BUDGET_CENTS, PilotBudget},
    market::{
        MarketPolicy,
        ioc::Snapshot,
        sell::{InventoryObservation, OfflineSellPlan, SellControls, SellPolicy},
    },
};

fn snapshot() -> Snapshot {
    serde_json::from_str(include_str!("../fixtures/btc-ioc.json")).unwrap()
}
fn inventory() -> InventoryObservation {
    serde_json::from_str(include_str!("../fixtures/btc-sell-inventory.json")).unwrap()
}
fn policy() -> MarketPolicy {
    MarketPolicy {
        max_quote_age_ms: 1000,
        max_round_trip_ms: 500,
        max_future_skew_ms: 100,
        max_spread_basis_points: 10,
    }
}
fn controls<'a>(size: &'a str, floor: &'a str, order_policy: SellPolicy) -> SellControls<'a> {
    SellControls {
        base_size: size,
        hard_floor_usd: floor,
        order_policy,
    }
}
fn ioc(bps: u16) -> SellPolicy {
    SellPolicy::Ioc { slippage_bps: bps }
}
fn passive(bps: u32) -> SellPolicy {
    SellPolicy::Passive { offset_bps: bps }
}
fn plan(size: &str, floor: &str, kind: SellPolicy) -> OfflineSellPlan {
    snapshot()
        .plan_sell(&inventory(), 1200, policy(), controls(size, floor, kind))
        .unwrap()
}

#[test]
fn passive_ask_and_ioc_bid_have_distinct_price_protection() {
    let s = plan("0.001", "46000", passive(5));
    assert_eq!(s.limit_usd, "46941.46");
    assert_eq!(s.price_reference_usd, "46918.00");
    assert_eq!(plan("0.001", "46000", passive(0)).limit_usd, "46918.00");
    assert_eq!(plan("0.001", "46000", ioc(0)).limit_usd, "46917.99");
    let s = plan("0.001", "46000", ioc(2));
    assert_eq!(s.limit_usd, "46908.61");
    assert_eq!(s.policy_limit_ticks, 4_690_861);
    assert_eq!(s.limit_notional_usd, "46.90861");
    assert_eq!(s.modeled_fee_usd, "0.4690861");
    assert_eq!(s.modeled_net_usd, "46.4395239");
    let capped = plan("0.001", "46915", ioc(2));
    assert_eq!(capped.limit_usd, "46915.00");
    assert!(capped.floor_constrained);
    assert!(!s.floor_constrained);
    for bps in 0..=50_u16 {
        let s = plan("0.001", "46000", ioc(bps));
        let expected = (4_691_799_u128 * (10_000 - u128::from(bps))).div_ceil(10_000);
        assert_eq!(u128::from(s.limit_ticks), expected);
        let s = plan("0.001", "46000", passive(u32::from(bps)));
        let expected = if bps == 0 {
            0
        } else {
            (4_691_800_u128 * u128::from(bps)).div_ceil(10_000).max(10)
        };
        assert_eq!(u128::from(s.limit_ticks), 4_691_800 + expected);
    }
}

#[test]
fn refuses_malformed_price_and_quantity_instead_of_adjusting_them() {
    let s = snapshot();
    let inv = inventory();
    for (size, floor, kind) in [
        ("0", "46000", ioc(2)),
        ("-0.001", "46000", ioc(2)),
        ("1e-3", "46000", ioc(2)),
        ("0.001000001", "46000", ioc(2)),
        ("0.00150001", "46000", ioc(2)),
        ("0.00000001", "46000", ioc(2)),
        ("0.001", "46918", ioc(2)),
        ("0.001", "46941.47", passive(5)),
        ("0.001", "46900.001", ioc(2)),
        ("0.001", "0", passive(0)),
        ("0.001", "46000", ioc(51)),
        ("0.001", "46000", passive(51)),
    ] {
        assert!(
            s.plan_sell(&inv, 1200, policy(), controls(size, floor, kind))
                .is_err(),
            "{size} {floor} {kind:?}"
        );
    }
    let exact = plan("0.00150000", "46000", ioc(2));
    assert_eq!(exact.available_whole_lots, 150000);
    assert_eq!(exact.quantity_lots, 150000);
    assert_eq!(exact.remaining_available_whole_lots, 0);
    assert_eq!(exact.available_base, "0.001500009");
}

#[test]
fn inventory_scope_and_freshness_fail_closed() {
    let cases: &[fn(&mut InventoryObservation)] = &[
        |i| i.product_id = "ETH-USD".into(),
        |i| i.base_currency = "ETH".into(),
        |i| i.observed_at_ms = 199,
        |i| i.observed_at_ms = 1201,
        |i| i.complete_and_idle = false,
        |i| i.available_base = "0.002000001".into(),
        |i| i.available_base = "0".into(),
        |i| i.available_base = "0.000000009".into(),
        |i| i.settled_base = "0.0001".into(),
        |i| i.available_base = "-1".into(),
        |i| i.available_base = "1000000000000000000000000000000000000".into(),
    ];
    for change in cases {
        let mut inv = inventory();
        change(&mut inv);
        assert!(
            snapshot()
                .plan_sell(&inv, 1200, policy(), controls("0.001", "46000", ioc(2)))
                .is_err(),
            "{inv:?}"
        );
    }
}

#[test]
fn stale_crossed_or_ineligible_market_is_refused() {
    let cases: &[fn(&mut Snapshot)] = &[
        |s| s.book.received_at_ms = 1201,
        |s| s.book.venue_time_ms = 199,
        |s| s.book.requested_at_ms = 1,
        |s| s.book.bid_price = s.book.ask_price.clone(),
        |s| s.book.ask_price = "47000".into(),
        |s| s.book.bid_size = "0.000000001".into(),
        |s| s.book.ask_size = "0".into(),
        |s| s.product.product_type = "FUTURE".into(),
        |s| s.product.product_id = "ETH-USD".into(),
        |s| s.product.status = "offline".into(),
        |s| s.product.cancel_only = true,
        |s| s.product.trading_disabled = true,
        |s| s.product.is_disabled = true,
        |s| s.product.quote_min_size = "100".into(),
        |s| s.product.base_min_size = "0.002".into(),
    ];
    for change in cases {
        let mut s = snapshot();
        change(&mut s);
        for kind in [passive(5), ioc(2)] {
            assert!(
                s.plan_sell(
                    &inventory(),
                    1200,
                    policy(),
                    controls("0.001", "46000", kind)
                )
                .is_err(),
                "{kind:?} {s:?}"
            );
        }
    }
    for post_only in [true, false] {
        let mut s = snapshot();
        s.product.post_only = post_only;
        s.product.limit_only = !post_only;
        assert!(
            s.plan_sell(
                &inventory(),
                1200,
                policy(),
                controls("0.001", "46000", ioc(2))
            )
            .is_err()
        );
        assert!(
            s.plan_sell(
                &inventory(),
                1200,
                policy(),
                controls("0.001", "46000", passive(5))
            )
            .is_ok()
        );
    }
}

#[test]
fn deterministic_report_cannot_expose_live_intent_or_approval() {
    let p = plan("0.001", "46000", ioc(2));
    let j = serde_json::to_value(&p).unwrap();
    assert_eq!(
        j,
        serde_json::to_value(plan("0.001", "46000", ioc(2))).unwrap()
    );
    assert_eq!(j["mode"], "OfflineOnly");
    assert_eq!(j["side"], "SELL");
    for key in [
        "venue_preview_verified",
        "risk_approved",
        "reservation_created",
        "trading_authorized",
    ] {
        assert_eq!(j[key], false);
    }
    assert_eq!(j["submission_requests"], 0);
    for key in [
        "client_order_id",
        "approval_id",
        "order_payload",
        "portfolio_id",
    ] {
        assert!(j.get(key).is_none());
    }
    assert_eq!(MAX_BUDGET_CENTS, 2500);
    assert!(PilotBudget::from_usd("25.01").is_err());
}
