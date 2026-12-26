use pauli_intent::budget::{MAX_BUDGET_CENTS, OfflineBudget, PilotBudget};
use pauli_intent::market::MarketPolicy;
use pauli_intent::market::ioc::Snapshot;
use pauli_intent::market::ioc_policy::{DEFAULT_SLIPPAGE_BPS, MAX_SLIPPAGE_BPS, OfflineIocBuyPlan};

fn snapshot() -> Snapshot {
    serde_json::from_str(include_str!("../fixtures/btc-ioc.json")).unwrap()
}

fn policy() -> MarketPolicy {
    MarketPolicy {
        max_quote_age_ms: 1000,
        max_round_trip_ms: 500,
        max_future_skew_ms: 100,
        max_spread_basis_points: 10,
    }
}

fn plan(budget: &str, slippage: u16, ceiling: &str) -> OfflineIocBuyPlan {
    snapshot()
        .plan_offline(
            1200,
            policy(),
            OfflineBudget::from_usd(budget).unwrap(),
            slippage,
            ceiling,
        )
        .unwrap()
}

#[test]
fn legacy_ioc_economics_and_live_budget_remain_unchanged() {
    let p = plan("25", DEFAULT_SLIPPAGE_BPS, "46930");
    let old = snapshot()
        .plan(
            1200,
            policy(),
            PilotBudget::from_usd("25").unwrap(),
            2,
            "46930",
        )
        .unwrap();
    assert_eq!(p.limit_usd, "46927.38");
    assert_eq!(p.limit_usd, old.limit_price());
    assert_eq!(p.quantity_lots, 52741);
    assert_eq!(p.quantity_lots, old.sizing().quantity.lots());
    assert_eq!(p.limit_notional_usd, "24.7499694858");
    assert_eq!(p.modeled_total_reserve_cents, old.sizing().reserved_cents);
    assert_eq!(MAX_BUDGET_CENTS, 2500);
    assert!(PilotBudget::from_usd("25.01").is_err());
    assert!(PilotBudget::from_usd("1000").is_err());
}

#[test]
fn price_protection_has_three_explicit_boundaries() {
    let p = plan("25", 2, "46930");
    assert_eq!(p.collar_ticks, 4_692_738);
    assert_eq!(p.advance_ticks, 938);
    assert!(!p.ceiling_constrained);
    let constrained = plan("25", 2, "46919");
    assert_eq!(constrained.limit_usd, "46919.00");
    assert_eq!(constrained.advance_ticks, 100);
    assert!(constrained.ceiling_constrained);
    assert_eq!(constrained.collar_ticks, p.collar_ticks);
    let ask = plan("25", 0, "47000");
    assert_eq!(ask.limit_usd, "46918.00");
    assert_eq!(ask.advance_ticks, 0);
    assert!(!ask.ceiling_constrained);
    assert!(plan("25", 2, "46918.00").ceiling_constrained);
    assert!(!plan("25", 2, "46927.38").ceiling_constrained);
    for ceiling in ["46917.99", "46918.001", "0", "-1", "1e6"] {
        assert!(
            snapshot()
                .plan_offline(
                    1200,
                    policy(),
                    OfflineBudget::from_usd("25").unwrap(),
                    2,
                    ceiling
                )
                .is_err(),
            "{ceiling}"
        );
    }
}

#[test]
fn exact_maximal_whole_lots_at_worst_price_across_grid() {
    let ask = 4_691_800_u128;
    for budget in ["2", "5.03", "10", "25", "25.01", "100", "250", "1000"] {
        for slippage in [0_u16, 1, 2, 12, MAX_SLIPPAGE_BPS] {
            for ceiling in ["46918.00", "46919.00", "47000.00", "48000.00"] {
                let p = plan(budget, slippage, ceiling);
                let ceiling_ticks = ceiling.replace('.', "").parse::<u128>().unwrap();
                let collar = ask * (10_000 + u128::from(slippage)) / 10_000;
                let limit = ceiling_ticks.min(collar);
                let reserve = |lots: u64| {
                    let gross = (limit * u128::from(lots)).div_ceil(100_000_000);
                    (gross * 10_100).div_ceil(10_000)
                };
                assert_eq!(u128::from(p.limit_ticks), limit);
                assert!(limit >= ask);
                assert_eq!(
                    u128::from(p.modeled_total_reserve_cents),
                    reserve(p.quantity_lots)
                );
                assert!(reserve(p.quantity_lots) <= u128::from(p.modeled_budget_cents));
                assert!(reserve(p.quantity_lots + 1) > u128::from(p.modeled_budget_cents));
                assert_eq!(p.ceiling_constrained, ceiling_ticks < collar);
            }
        }
    }
}

#[test]
fn strict_slippage_budget_and_quote_minimum() {
    let s = snapshot();
    let b = OfflineBudget::from_usd("100").unwrap();
    for invalid in [51, u16::MAX] {
        assert!(s.plan_offline(1200, policy(), b, invalid, "48000").is_err());
    }
    for invalid in ["0", "1000.01", "-1", "1.001", "1e2", " 25"] {
        assert!(OfflineBudget::from_usd(invalid).is_err(), "{invalid}");
    }
    assert!(
        s.plan_offline(
            1200,
            policy(),
            OfflineBudget::from_usd("1").unwrap(),
            2,
            "48000"
        )
        .is_err()
    );
}

#[test]
fn rejects_stale_invalid_and_ineligible_observations() {
    let b = OfflineBudget::from_usd("25").unwrap();
    assert!(
        snapshot()
            .plan_offline(2500, policy(), b, 2, "48000")
            .is_err()
    );
    let cases: &[fn(&mut Snapshot)] = &[
        |s| s.book.received_at_ms = 1201,
        |s| s.book.requested_at_ms = 1200,
        |s| s.book.requested_at_ms = 1,
        |s| s.book.venue_time_ms = 1,
        |s| s.book.venue_time_ms = 1400,
        |s| s.book.bid_price = s.book.ask_price.clone(),
        |s| s.book.bid_price = "46919".into(),
        |s| s.book.ask_price = "47000".into(),
        |s| s.book.ask_price = "46918.001".into(),
        |s| s.book.ask_size = "0".into(),
        |s| s.book.bid_size = "0.000000001".into(),
        |s| s.book.product_id = "ETH-USD".into(),
        |s| s.product.product_id = "ETH-USD".into(),
        |s| s.product.product_type = "FUTURE".into(),
        |s| s.product.status = "offline".into(),
        |s| s.product.post_only = true,
        |s| s.product.limit_only = true,
        |s| s.product.cancel_only = true,
        |s| s.product.trading_disabled = true,
        |s| s.product.is_disabled = true,
        |s| s.product.quote_min_size = "25".into(),
        |s| s.product.quote_min_size = "0".into(),
        |s| s.product.base_min_size = "1".into(),
    ];
    for (i, change) in cases.iter().enumerate() {
        let mut s = snapshot();
        change(&mut s);
        assert!(
            s.plan_offline(1200, policy(), b, 2, "48000").is_err(),
            "case {i}"
        );
    }
}

#[test]
fn report_is_deterministic_and_non_authorizing() {
    let p = plan("1000", 50, "48000");
    let report = serde_json::to_value(&p).unwrap();
    assert_eq!(
        report,
        serde_json::to_value(plan("1000", 50, "48000")).unwrap()
    );
    assert_eq!(report["schema"], "pauli.offline-ioc-buy-plan.v1");
    assert_eq!(report["mode"], "OfflineOnly");
    assert_eq!(report["order_policy"], "marketable-limit-ioc");
    assert_eq!(report["modeled_budget_cents"], 100_000);
    for key in [
        "venue_preview_verified",
        "risk_approved",
        "reservation_created",
        "trading_authorized",
    ] {
        assert_eq!(report[key], false);
    }
    assert_eq!(report["submission_requests"], 0);
    for key in [
        "order_payload",
        "approval_id",
        "portfolio_id",
        "client_order_id",
    ] {
        assert!(report.get(key).is_none());
    }
}
