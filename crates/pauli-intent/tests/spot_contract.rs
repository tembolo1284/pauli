use pauli_intent::market::{MarketPolicy, ioc::Snapshot};
use pauli_intent::spot_contract::{BookUnits, SpotContract, SpotProduct as P};

fn snapshot(product: P) -> Snapshot {
    serde_json::from_str(match product {
        P::Btc => include_str!("../fixtures/btc-ioc.json"),
        P::Eth => include_str!("../fixtures/eth-spot-contract.json"),
        _ => panic!("no fixture"),
    })
    .unwrap()
}

fn policy() -> MarketPolicy {
    MarketPolicy {
        max_quote_age_ms: 1000,
        max_round_trip_ms: 500,
        max_future_skew_ms: 50,
        max_spread_basis_points: 100,
    }
}

#[test]
fn canonical_universe_is_not_an_execution_allowlist() {
    for p in P::ALL {
        assert_eq!(P::parse(p.product_id()).unwrap(), p);
        assert_eq!(p.offline_contract_enabled(), matches!(p, P::Btc | P::Eth));
    }
    for bad in ["eth-usd", "ETH-USDC", " ETH-USD", "ETH-PERP", "DOGE-USD"] {
        assert!(P::parse(bad).is_err());
    }
    for p in [P::Sol, P::Ada, P::Xrp, P::Link] {
        let mut public = snapshot(P::Eth).product;
        public.product_id = p.product_id().into();
        public.base_currency_id = p.base_currency().into();
        assert!(SpotContract::from_public(p, &public).is_err());
    }
}

#[test]
fn exact_distinct_grids_and_minima() {
    let btc = snapshot(P::Btc);
    let eth = snapshot(P::Eth);
    let b = SpotContract::from_public(P::Btc, &btc.product).unwrap();
    let e = SpotContract::from_public(P::Eth, &eth.product).unwrap();
    assert_eq!(b.instrument().id().as_str(), "CRYPTO:SPOT:BTC:USD");
    assert_eq!(e.instrument().id().as_str(), "CRYPTO:SPOT:ETH:USD");
    assert_eq!(
        e.instrument().quantity_increment().format_count(1),
        "0.000002"
    );
    assert_eq!(e.instrument().price_increment().format_count(1), "0.05");
    assert_eq!(e.instrument().minimum_quantity().lots(), 2);
    assert_eq!(e.minimum_quote().to_string(), "1.5");
    assert_eq!(
        b.book_units(&btc.book, 1200, policy()).unwrap(),
        BookUnits {
            bid_ticks: 4691799,
            ask_ticks: 4691800,
            bid_lots: 100000,
            ask_lots: 10000
        }
    );
    assert_eq!(
        e.book_units(&eth.book, 1200, policy()).unwrap(),
        BookUnits {
            bid_ticks: 70002,
            ask_ticks: 70003,
            bid_lots: 1501,
            ask_lots: 50
        }
    );
    assert!(b.book_units(&eth.book, 1200, policy()).is_err());
    assert!(e.book_units(&btc.book, 1200, policy()).is_err());
}

#[test]
fn wrong_identity_status_and_invalid_rules_refuse() {
    let original = snapshot(P::Eth).product;
    assert!(SpotContract::from_public(P::Btc, &original).is_err());
    for (field, value) in [
        ("product_type", "FUTURE"),
        ("base_currency_id", "BTC"),
        ("quote_currency_id", "USDC"),
        ("status", "offline"),
        ("base_increment", "0"),
        ("price_increment", "1e-2"),
        ("base_min_size", "0"),
        ("quote_min_size", "0"),
        ("quote_min_size", "-1"),
    ] {
        let mut json = serde_json::to_value(&original).unwrap();
        json[field] = value.into();
        let changed = serde_json::from_value(json).unwrap();
        assert!(
            SpotContract::from_public(P::Eth, &changed).is_err(),
            "{field}"
        );
    }
    for flag in ["is_disabled", "trading_disabled", "cancel_only"] {
        let mut json = serde_json::to_value(&original).unwrap();
        json[flag] = true.into();
        let changed = serde_json::from_value(json).unwrap();
        assert!(
            SpotContract::from_public(P::Eth, &changed).is_err(),
            "{flag}"
        );
    }
}

#[test]
fn changed_metadata_and_restricted_ioc_refuse_continuity() {
    let original = snapshot(P::Eth).product;
    let contract = SpotContract::from_public(P::Eth, &original).unwrap();
    assert!(contract.ioc_compatible());
    assert!(contract.verify_unchanged(&original).is_ok());
    for (field, value) in [
        ("base_increment", "0.000001"),
        ("price_increment", "0.01"),
        ("base_min_size", "0.000010"),
        ("base_min_size", "0.000004"),
        ("quote_min_size", "2"),
    ] {
        let mut json = serde_json::to_value(&original).unwrap();
        json[field] = value.into();
        let changed = serde_json::from_value(json).unwrap();
        assert!(contract.verify_unchanged(&changed).is_err(), "{field}");
    }
    for flag in ["limit_only", "post_only"] {
        let mut json = serde_json::to_value(&original).unwrap();
        json[flag] = true.into();
        let changed = serde_json::from_value(json).unwrap();
        assert!(
            !SpotContract::from_public(P::Eth, &changed)
                .unwrap()
                .ioc_compatible()
        );
        assert!(contract.verify_unchanged(&changed).is_err());
    }
}

#[test]
fn bad_book_units_and_timestamps_refuse() {
    let eth = snapshot(P::Eth);
    let contract = SpotContract::from_public(P::Eth, &eth.product).unwrap();
    for (field, value) in [
        ("bid_price", "3500.11"),
        ("ask_price", "3500.10"),
        ("bid_size", "0.000003"),
        ("ask_size", "0"),
        ("ask_size", "18446744073709551615"),
        ("ask_price", "4000"),
    ] {
        let mut json = serde_json::to_value(&eth.book).unwrap();
        json[field] = value.into();
        let book = serde_json::from_value(json).unwrap();
        assert!(
            contract.book_units(&book, 1200, policy()).is_err(),
            "{field}"
        );
    }
    assert!(contract.book_units(&eth.book, 3000, policy()).is_err());
    assert!(contract.book_units(&eth.book, 1099, policy()).is_err());
    let mut late = eth.book;
    late.venue_time_ms = 1400;
    assert!(contract.book_units(&late, 1200, policy()).is_err());
}

#[test]
fn observation_contract_does_not_enable_existing_eth_planners() {
    use pauli_intent::budget::{OfflineBudget, PilotBudget};
    use pauli_intent::market::{
        passive::PassiveSnapshot,
        sell::{InventoryObservation, SellControls, SellPolicy},
    };
    let eth = snapshot(P::Eth);
    let budget = OfflineBudget::from_usd("25").unwrap();
    assert!(
        eth.plan_offline(1200, policy(), budget, 2, "3550.00")
            .is_err()
    );
    assert!(
        eth.plan(
            1200,
            policy(),
            PilotBudget::from_usd("25").unwrap(),
            2,
            "3550.00"
        )
        .is_err()
    );
    let inventory = InventoryObservation {
        product_id: "ETH-USD".into(),
        base_currency: "ETH".into(),
        observed_at_ms: 1150,
        complete_and_idle: true,
        settled_base: "0.1".into(),
        available_base: "0.1".into(),
    };
    assert!(
        eth.plan_sell(
            &inventory,
            1200,
            policy(),
            SellControls {
                base_size: "0.01",
                hard_floor_usd: "3400.00",
                order_policy: SellPolicy::Ioc { slippage_bps: 2 },
            }
        )
        .is_err()
    );
    let passive = PassiveSnapshot {
        product: eth.product,
        book: eth.book,
    };
    assert!(
        passive
            .plan_buy(1200, policy(), budget, 5, "3550.00")
            .is_err()
    );
}
