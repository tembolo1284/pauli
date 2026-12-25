use pauli_core::{PriceTicks, Side};
use pauli_intent::budget::{
    MAX_BUDGET_CENTS, MAX_OFFLINE_BUDGET_CENTS, OfflineBudget, PilotBudget,
};
use pauli_intent::market::{
    MarketPolicy,
    passive::{OfflineBuyPlan, PassiveSnapshot, passive_offset_ticks},
    passive_limit,
};

fn snapshot() -> PassiveSnapshot {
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

fn plan(budget: &str, offset: u32) -> OfflineBuyPlan {
    snapshot()
        .plan_buy(
            1200,
            policy(),
            OfflineBudget::from_usd(budget).unwrap(),
            offset,
            "47000",
        )
        .unwrap()
}

#[test]
fn default_pilot_economics_are_unchanged() {
    let data = snapshot();
    let spec = data.product.instrument_spec().unwrap();
    let p = plan("25.00", 5);
    let legacy = PilotBudget::from_usd("25.00").unwrap();
    let bid = passive_limit(&spec, &data.book, Side::Buy, 0, 1200, policy()).unwrap();
    let offset = passive_offset_ticks(bid.ticks(), 5).unwrap();
    let price = passive_limit(&spec, &data.book, Side::Buy, offset, 1200, policy()).unwrap();
    let size = legacy.size(&spec, price).unwrap();
    assert_eq!(p.offset_ticks, 2346);
    assert_eq!(p.limit_usd, "46894.53");
    assert_eq!(p.quantity_lots, 52778);
    assert_eq!(p.limit_notional_usd, "24.7499950434");
    assert_eq!(p.quantity_lots, size.quantity.lots());
    assert_eq!(p.limit_notional_usd, size.limit_notional.to_string());
    assert_eq!(p.modeled_total_reserve_cents, size.reserved_cents);
    assert_eq!(p.modeled_total_reserve_cents, 2500);
}

#[test]
fn larger_offline_budgets_do_not_expand_pilot_authority() {
    assert_eq!(MAX_BUDGET_CENTS, 2500);
    assert_eq!(MAX_OFFLINE_BUDGET_CENTS, 100000);
    for denied in ["25.01", "100", "1000"] {
        assert!(PilotBudget::from_usd(denied).is_err());
    }
    let p = plan("100.00", 12);
    assert_eq!(p.limit_usd, "46861.68");
    assert_eq!(p.offset_ticks, 5631);
    assert_eq!(p.quantity_lots, 211260);
    assert_eq!(p.limit_notional_usd, "98.999985168");
    assert_eq!(p.rounded_notional_cents, 9900);
    assert_eq!(p.modeled_fee_reserve_cents, 99);
    assert_eq!(p.modeled_total_reserve_cents, 9999);
    assert_eq!(p.unused_budget_cents, 1);
    assert_eq!(plan("1000", 50).modeled_total_reserve_cents, 100000);
}

#[test]
fn zero_offset_joins_bid_in_offline_mode_only() {
    let p = plan("10", 0);
    assert_eq!(p.offset_ticks, 0);
    assert_eq!(p.limit_usd, p.bid_usd);
    assert_eq!(p.quantity_lots, 21100);
    assert_eq!(p.spread_ticks, 1);
    assert!(passive_offset_ticks(4_691_799, 0).is_err());
    assert_eq!(passive_offset_ticks(1000, 1).unwrap(), 10);
    assert!(passive_offset_ticks(5, 1).is_err());
}

#[test]
fn exact_maximal_whole_lots_for_budget_and_offset_grid() {
    let data = snapshot();
    let spec = data.product.instrument_spec().unwrap();
    for budget in ["2", "5.03", "10", "25", "25.01", "100", "250", "1000"] {
        for offset in [0_u32, 1, 5, 12, 50] {
            let p = plan(budget, offset);
            let bid = 4_691_799_u64;
            let actual_offset = if offset == 0 {
                0
            } else {
                (bid * u64::from(offset)).div_ceil(10_000).max(10)
            };
            let limit = bid - actual_offset;
            let reserve = |lots| {
                // Fixture units: 1-cent tick and 1e-8 BTC lot. Gross
                // cents = tick-lots / 1e8, rounded upward before fees.
                let gross_cents = (u128::from(limit) * u128::from(lots)).div_ceil(100_000_000);
                (gross_cents * 10_100).div_ceil(10_000)
            };
            assert!(reserve(p.quantity_lots) <= u128::from(p.modeled_budget_cents));
            assert!(reserve(p.quantity_lots + 1) > u128::from(p.modeled_budget_cents));
            assert_eq!(
                reserve(p.quantity_lots),
                u128::from(p.modeled_total_reserve_cents)
            );
            assert_eq!(
                p.limit_usd,
                spec.format_price(PriceTicks::new(limit).unwrap())
            );
        }
    }
}

#[test]
fn strict_budget_and_offset_boundaries() {
    for invalid in [
        "",
        "0",
        "-2",
        "+2",
        "1e2",
        "1.001",
        "1.",
        ".5",
        " 25",
        "1000.01",
        "18446744073709551615",
    ] {
        assert!(OfflineBudget::from_usd(invalid).is_err(), "{invalid}");
    }
    let data = snapshot();
    for offset in [51, u32::MAX] {
        assert!(
            data.plan_buy(
                1200,
                policy(),
                OfflineBudget::from_usd("25").unwrap(),
                offset,
                "47000"
            )
            .is_err()
        );
    }
    assert!(
        data.plan_buy(
            1200,
            policy(),
            OfflineBudget::from_usd("1").unwrap(),
            5,
            "47000"
        )
        .is_err()
    );
}

#[test]
fn hard_ceiling_never_silently_reprices() {
    let data = snapshot();
    let b = OfflineBudget::from_usd("25").unwrap();
    for bad in ["0", "46894.52", "46894.531", "-1", "1e6"] {
        assert!(data.plan_buy(1200, policy(), b, 5, bad).is_err(), "{bad}");
    }
    let p = data.plan_buy(1200, policy(), b, 5, "46894.53").unwrap();
    assert_eq!(p.limit_usd, p.hard_ceiling_usd);
}

#[test]
fn stale_crossed_wrong_product_and_invalid_sizes_refuse() {
    let b = OfflineBudget::from_usd("100").unwrap();
    assert!(snapshot().plan_buy(2500, policy(), b, 5, "47000").is_err());
    let mut cases = Vec::new();
    let mut x = snapshot();
    x.book.venue_time_ms = 1500;
    cases.push(x);
    let mut x = snapshot();
    x.book.requested_at_ms = 1200;
    cases.push(x);
    let mut x = snapshot();
    x.book.ask_price = x.book.bid_price.clone();
    cases.push(x);
    let mut x = snapshot();
    x.book.ask_price = "50000".into();
    cases.push(x);
    let mut x = snapshot();
    x.book.bid_price = "46917.991".into();
    cases.push(x);
    let mut x = snapshot();
    x.book.product_id = "ETH-USD".into();
    cases.push(x);
    let mut x = snapshot();
    x.product.product_id = "ETH-USD".into();
    cases.push(x);
    let mut x = snapshot();
    x.book.bid_size = "0".into();
    cases.push(x);
    let mut x = snapshot();
    x.book.ask_size = "0.000000001".into();
    cases.push(x);
    for (i, data) in cases.iter().enumerate() {
        assert!(
            data.plan_buy(1200, policy(), b, 5, "47000").is_err(),
            "case {i}"
        );
    }
}

#[test]
fn product_restrictions_and_venue_minima_are_checked() {
    let b = OfflineBudget::from_usd("25").unwrap();
    let mut cases = Vec::new();
    let mut x = snapshot();
    x.product.trading_disabled = true;
    cases.push(x);
    let mut x = snapshot();
    x.product.is_disabled = true;
    cases.push(x);
    let mut x = snapshot();
    x.product.cancel_only = true;
    cases.push(x);
    let mut x = snapshot();
    x.product.status = "offline".into();
    cases.push(x);
    let mut x = snapshot();
    x.product.product_type = "FUTURE".into();
    cases.push(x);
    let mut x = snapshot();
    x.product.quote_min_size = "25".into();
    cases.push(x);
    let mut x = snapshot();
    x.product.quote_min_size = "0".into();
    cases.push(x);
    let mut x = snapshot();
    x.product.base_min_size = "1".into();
    cases.push(x);
    for (i, data) in cases.iter().enumerate() {
        assert!(
            data.plan_buy(1200, policy(), b, 5, "47000").is_err(),
            "case {i}"
        );
    }
    let mut data = snapshot();
    data.product.post_only = true;
    data.product.limit_only = true;
    assert!(data.plan_buy(1200, policy(), b, 5, "47000").is_ok());
}

#[test]
fn deterministic_report_carries_no_authority_or_order_payload() {
    let p = plan("100", 12);
    let bytes = serde_json::to_vec(&p).unwrap();
    assert_eq!(bytes, serde_json::to_vec(&plan("100", 12)).unwrap());
    let v = serde_json::to_value(p).unwrap();
    assert_eq!(v["schema"], "pauli.offline-passive-buy-plan.v1");
    assert_eq!(v["mode"], "OfflineOnly");
    assert_eq!(v["order_policy"], "post-only-gtc");
    for k in [
        "venue_preview_verified",
        "risk_approved",
        "reservation_created",
        "trading_authorized",
    ] {
        assert_eq!(v[k], false);
    }
    assert_eq!(v["submission_requests"], 0);
    for k in [
        "client_order_id",
        "portfolio_id",
        "order_payload",
        "authorization",
    ] {
        assert!(v.get(k).is_none());
    }
}
