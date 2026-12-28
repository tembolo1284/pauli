use pauli_intent::budget::OfflineBudget;
use pauli_intent::decimal::ExactDecimal;
use pauli_intent::market::{
    MarketPolicy,
    ioc::Snapshot,
    passive::PassiveSnapshot,
    sell::{InventoryObservation, SellControls, SellPolicy},
    spot_policy::{SpotPlanning, offline_policy_enabled},
};
use pauli_intent::spot_contract::{SpotContract, SpotProduct as P};

fn fixture(p: P) -> (Snapshot, InventoryObservation) {
    let (market, inventory) = match p {
        P::Btc => (
            include_str!("../fixtures/btc-ioc.json"),
            include_str!("../fixtures/btc-sell-inventory.json"),
        ),
        P::Eth => (
            include_str!("../fixtures/eth-spot-contract.json"),
            include_str!("../fixtures/eth-sell-inventory.json"),
        ),
        _ => panic!("unsupported fixture"),
    };
    (
        serde_json::from_str(market).unwrap(),
        serde_json::from_str(inventory).unwrap(),
    )
}

fn policy() -> MarketPolicy {
    MarketPolicy {
        max_quote_age_ms: 1000,
        max_round_trip_ms: 500,
        max_future_skew_ms: 50,
        max_spread_basis_points: 100,
    }
}

fn budget() -> OfflineBudget {
    OfflineBudget::from_usd("50").unwrap()
}

fn controls<'a>(size: &'a str, floor: &'a str, kind: SellPolicy) -> SellControls<'a> {
    SellControls {
        base_size: size,
        hard_floor_usd: floor,
        order_policy: kind,
    }
}

const PASSIVE: SellPolicy = SellPolicy::Passive { offset_bps: 5 };
const IOC: SellPolicy = SellPolicy::Ioc { slippage_bps: 2 };

#[test]
fn eth_buy_economics_and_maximal_lots_are_exact() {
    let (s, _) = fixture(P::Eth);
    let c = SpotContract::from_public(P::Eth, &s.product).unwrap();
    let p = SpotPlanning::new(&c, &s, 1200, policy()).unwrap();
    let passive = p.passive_buy(budget(), 5, "3550.00").unwrap();
    assert_eq!(passive.product_id, "ETH-USD");
    assert_eq!(passive.offset_ticks, 36);
    assert_eq!(passive.limit_usd, "3498.30");
    assert_eq!(passive.quantity_lots, 7074);
    assert_eq!(passive.base_size, "0.014148");
    assert_eq!(passive.modeled_total_reserve_cents, 5000);
    let ioc = p.ioc_buy(budget(), 2, "3550.00").unwrap();
    assert_eq!(ioc.product_id, "ETH-USD");
    assert_eq!(ioc.limit_usd, "3500.85");
    assert_eq!(ioc.advance_ticks, 14);
    assert_eq!(ioc.quantity_lots, 7069);
    assert_eq!(ioc.modeled_total_reserve_cents, 5000);
    for (price, lots, gross) in [
        (
            &passive.limit_usd,
            passive.quantity_lots,
            &passive.limit_notional_usd,
        ),
        (&ioc.limit_usd, ioc.quantity_lots, &ioc.limit_notional_usd),
    ] {
        let unit = ExactDecimal::parse(price)
            .unwrap()
            .checked_mul(ExactDecimal::parse("0.000002").unwrap())
            .unwrap();
        let exact = unit
            .checked_mul(ExactDecimal::parse(&lots.to_string()).unwrap())
            .unwrap();
        assert_eq!(exact.to_string(), *gross);
        let cap = ExactDecimal::parse("49.50").unwrap();
        assert!(!exact.compare(cap).unwrap().is_gt());
        assert!(
            exact
                .checked_add(unit)
                .unwrap()
                .compare(cap)
                .unwrap()
                .is_gt()
        );
    }
}

#[test]
fn eth_price_guards_are_directional() {
    let (s, i) = fixture(P::Eth);
    let c = SpotContract::from_public(P::Eth, &s.product).unwrap();
    let p = SpotPlanning::new(&c, &s, 1200, policy()).unwrap();
    assert_eq!(
        p.passive_buy(budget(), 0, "3550.00").unwrap().limit_usd,
        "3500.10"
    );
    assert_eq!(
        p.ioc_buy(budget(), 0, "3550.00").unwrap().limit_usd,
        "3500.15"
    );
    let capped = p.ioc_buy(budget(), 2, "3500.25").unwrap();
    assert!(capped.ceiling_constrained);
    assert_eq!(capped.limit_usd, "3500.25");
    for (bps, ceiling) in [(51, "3550.00"), (2, "3500.10"), (2, "3500.17")] {
        assert!(p.ioc_buy(budget(), bps, ceiling).is_err());
    }
    for (bps, ceiling) in [(51, "3550.00"), (5, "3498.25"), (5, "3498.31")] {
        assert!(p.passive_buy(budget(), bps, ceiling).is_err());
    }
    let capped = p.sell(&i, controls("0.006", "3500.00", IOC)).unwrap();
    assert!(capped.floor_constrained);
    assert_eq!(capped.limit_usd, "3500.00");
    assert!(p.sell(&i, controls("0.006", "3500.15", IOC)).is_err());
    assert!(p.sell(&i, controls("0.006", "3500.01", IOC)).is_err());
    assert!(p.sell(&i, controls("0.006", "3502.00", PASSIVE)).is_err());
    for kind in [
        SellPolicy::Passive { offset_bps: 51 },
        SellPolicy::Ioc { slippage_bps: 51 },
    ] {
        assert!(p.sell(&i, controls("0.006", "3400.00", kind)).is_err());
    }
}

#[test]
fn eth_sell_conserves_inventory_and_exact_quote_values() {
    let (s, i) = fixture(P::Eth);
    let c = SpotContract::from_public(P::Eth, &s.product).unwrap();
    let p = SpotPlanning::new(&c, &s, 1200, policy()).unwrap();
    let passive = p.sell(&i, controls("0.006", "3400.00", PASSIVE)).unwrap();
    assert_eq!(passive.product_id, "ETH-USD");
    assert_eq!(passive.limit_usd, "3501.95");
    assert_eq!(passive.available_whole_lots, 5000);
    assert_eq!(passive.quantity_lots, 3000);
    assert_eq!(passive.remaining_available_whole_lots, 2000);
    assert_eq!(passive.limit_notional_usd, "21.0117");
    assert_eq!(passive.modeled_fee_usd, "0.210117");
    assert_eq!(passive.modeled_net_usd, "20.801583");
    let ioc = p.sell(&i, controls("0.006", "3400.00", IOC)).unwrap();
    assert_eq!(ioc.limit_usd, "3499.40");
    assert_eq!(ioc.limit_notional_usd, "20.9964");
    assert_eq!(ioc.modeled_net_usd, "20.786436");
    let all = p.sell(&i, controls("0.010000", "3400.00", IOC)).unwrap();
    assert_eq!(all.remaining_available_whole_lots, 0);
    for amount in [
        "0", "0.010001", "0.010002", "0.000002", "0.000004", "0.0001",
    ] {
        assert!(
            p.sell(&i, controls(amount, "3400.00", IOC)).is_err(),
            "{amount}"
        );
    }
    assert!(
        p.ioc_buy(OfflineBudget::from_usd("1.50").unwrap(), 2, "3550.00")
            .is_err()
    );
}

#[test]
fn product_metadata_and_book_mismatch_refuse_before_planning() {
    let (eth, _) = fixture(P::Eth);
    let (btc, _) = fixture(P::Btc);
    let c = SpotContract::from_public(P::Eth, &eth.product).unwrap();
    assert!(SpotPlanning::new(&c, &btc, 1200, policy()).is_err());
    assert!(SpotPlanning::new(&c, &eth, 3000, policy()).is_err());
    for (field, value) in [
        ("price_increment", "0.01"),
        ("base_increment", "0.000001"),
        ("base_min_size", "0.000004"),
        ("quote_min_size", "1"),
        ("base_currency_id", "BTC"),
        ("quote_currency_id", "USDC"),
    ] {
        let mut changed = eth.clone();
        let mut v = serde_json::to_value(&eth.product).unwrap();
        v[field] = value.into();
        changed.product = serde_json::from_value(v).unwrap();
        assert!(
            SpotPlanning::new(&c, &changed, 1200, policy()).is_err(),
            "{field}"
        );
    }
    for (field, value) in [
        ("product_id", "BTC-USD"),
        ("bid_price", "3500.11"),
        ("ask_size", "0.000003"),
    ] {
        let mut changed = eth.clone();
        let mut v = serde_json::to_value(&eth.book).unwrap();
        v[field] = value.into();
        changed.book = serde_json::from_value(v).unwrap();
        assert!(
            SpotPlanning::new(&c, &changed, 1200, policy()).is_err(),
            "{field}"
        );
    }
    for product in P::ALL {
        assert_eq!(
            offline_policy_enabled(product),
            matches!(product, P::Btc | P::Eth)
        );
    }
}

#[test]
fn inventory_must_be_scoped_fresh_complete_and_settled() {
    let (s, i) = fixture(P::Eth);
    let c = SpotContract::from_public(P::Eth, &s.product).unwrap();
    let p = SpotPlanning::new(&c, &s, 1200, policy()).unwrap();
    for (field, value) in [
        ("product_id", serde_json::json!("BTC-USD")),
        ("base_currency", serde_json::json!("BTC")),
        ("observed_at_ms", serde_json::json!(100)),
        ("observed_at_ms", serde_json::json!(1201)),
        ("complete_and_idle", serde_json::json!(false)),
        ("available_base", serde_json::json!("0.020002")),
        ("settled_base", serde_json::json!("-1")),
    ] {
        let mut v = serde_json::to_value(&i).unwrap();
        v[field] = value;
        let i = serde_json::from_value(v).unwrap();
        assert!(
            p.sell(&i, controls("0.006", "3400.00", IOC)).is_err(),
            "{field}"
        );
    }
}

#[test]
fn restricted_public_flags_allow_passive_only() {
    for flag in ["limit_only", "post_only"] {
        let (mut s, i) = fixture(P::Eth);
        let original = SpotContract::from_public(P::Eth, &s.product).unwrap();
        let mut v = serde_json::to_value(&s.product).unwrap();
        v[flag] = true.into();
        s.product = serde_json::from_value(v).unwrap();
        assert!(SpotPlanning::new(&original, &s, 1200, policy()).is_err());
        let c = SpotContract::from_public(P::Eth, &s.product).unwrap();
        let p = SpotPlanning::new(&c, &s, 1200, policy()).unwrap();
        assert!(p.passive_buy(budget(), 5, "3550.00").is_ok());
        assert!(p.sell(&i, controls("0.006", "3400.00", PASSIVE)).is_ok());
        assert!(p.ioc_buy(budget(), 2, "3550.00").is_err());
        assert!(p.sell(&i, controls("0.006", "3400.00", IOC)).is_err());
    }
}

#[test]
fn btc_product_scoped_output_matches_legacy_byte_for_byte() {
    let (s, i) = fixture(P::Btc);
    let c = SpotContract::from_public(P::Btc, &s.product).unwrap();
    let p = SpotPlanning::new(&c, &s, 1200, policy()).unwrap();
    let passive = PassiveSnapshot {
        product: s.product.clone(),
        book: s.book.clone(),
    };
    assert_eq!(
        serde_json::to_vec(&p.passive_buy(budget(), 5, "47000.00").unwrap()).unwrap(),
        serde_json::to_vec(
            &passive
                .plan_buy(1200, policy(), budget(), 5, "47000.00")
                .unwrap()
        )
        .unwrap()
    );
    assert_eq!(
        serde_json::to_vec(&p.ioc_buy(budget(), 2, "47000.00").unwrap()).unwrap(),
        serde_json::to_vec(
            &s.plan_offline(1200, policy(), budget(), 2, "47000.00")
                .unwrap()
        )
        .unwrap()
    );
    for kind in [PASSIVE, IOC] {
        let ctrl = controls("0.001", "46000.00", kind);
        assert_eq!(
            serde_json::to_vec(&p.sell(&i, ctrl).unwrap()).unwrap(),
            serde_json::to_vec(&s.plan_sell(&i, 1200, policy(), ctrl).unwrap()).unwrap()
        );
    }
}

#[test]
fn all_eth_reports_carry_no_execution_authority() {
    let (s, i) = fixture(P::Eth);
    let c = SpotContract::from_public(P::Eth, &s.product).unwrap();
    let p = SpotPlanning::new(&c, &s, 1200, policy()).unwrap();
    for report in [
        serde_json::to_value(p.passive_buy(budget(), 5, "3550.00").unwrap()).unwrap(),
        serde_json::to_value(p.ioc_buy(budget(), 2, "3550.00").unwrap()).unwrap(),
        serde_json::to_value(p.sell(&i, controls("0.006", "3400.00", PASSIVE)).unwrap()).unwrap(),
        serde_json::to_value(p.sell(&i, controls("0.006", "3400.00", IOC)).unwrap()).unwrap(),
    ] {
        assert_eq!(report["mode"], "OfflineOnly");
        for flag in [
            "venue_preview_verified",
            "risk_approved",
            "reservation_created",
            "trading_authorized",
        ] {
            assert_eq!(report[flag], false);
        }
        assert_eq!(report["submission_requests"], 0);
        for absent in [
            "client_order_id",
            "portfolio_id",
            "approval_id",
            "order_configuration",
        ] {
            assert!(report.get(absent).is_none());
        }
    }
}
