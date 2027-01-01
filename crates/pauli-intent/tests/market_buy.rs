use pauli_intent::context::BalanceEvidence;
use pauli_intent::market::{
    MarketPolicy,
    ioc::Snapshot,
    spot_policy::{
        SpotPlanning,
        market_buy::{MarketBuy, QuoteRules, check_funding},
    },
};
use pauli_intent::spot_contract::{SpotContract, SpotProduct as P};

const ID: &str = "11111111-1111-4111-8111-111111111111";

fn rules(product: P) -> QuoteRules<'static> {
    QuoteRules {
        product,
        quote_increment: "0.01",
        quote_max_size: "2000",
        view_only: false,
        auction_mode: false,
    }
}

fn snapshot(p: P) -> Snapshot {
    serde_json::from_str(if p == P::Btc {
        include_str!("../fixtures/btc-ioc.json")
    } else {
        include_str!("../fixtures/eth-spot-contract.json")
    })
    .unwrap()
}

fn plan(p: P, usd: &str, q: QuoteRules<'_>) -> Result<MarketBuy, pauli_intent::IntentError> {
    check(p, usd, q, &snapshot(p))
}

fn check(
    p: P,
    usd: &str,
    q: QuoteRules<'_>,
    s: &Snapshot,
) -> Result<MarketBuy, pauli_intent::IntentError> {
    let c = SpotContract::from_public(p, &s.product)?;
    let policy = MarketPolicy {
        max_quote_age_ms: 1000,
        max_round_trip_ms: 500,
        max_future_skew_ms: 50,
        max_spread_basis_points: 100,
    };
    SpotPlanning::new(&c, s, 1200, policy)?.market_buy(usd, q)
}

#[test]
fn principal_and_fees_are_separate() {
    for (p, usd, cents, fee) in [
        (P::Btc, "40", 4000, 40),
        (P::Eth, "50.00", 5000, 50),
        (P::Eth, "1.51", 151, 2),
        (P::Btc, "1000", 100000, 1000),
    ] {
        let b = plan(p, usd, rules(p)).unwrap();
        assert_eq!(b.product(), p);
        assert_eq!((b.principal_cents(), b.modeled_fee_cents()), (cents, fee));
        assert_eq!(b.modeled_debit_cents(), cents + fee);
    }
}

#[test]
fn refuses_bad_amounts_and_product_drift() {
    let q = rules(P::Btc);
    for x in [
        "",
        "0",
        ".5",
        "-2",
        "1e2",
        "1.001",
        "1.",
        " 2",
        "0.99",
        "1000.01",
        "18446744073709551616",
    ] {
        assert!(plan(P::Btc, x, q).is_err());
    }
    assert!(plan(P::Eth, "1.49", rules(P::Eth)).is_err());
    for p in [P::Eth, P::Sol, P::Ada, P::Xrp, P::Link] {
        assert!(plan(P::Btc, "40", rules(p)).is_err());
    }
    for bad in [
        QuoteRules {
            view_only: true,
            ..q
        },
        QuoteRules {
            auction_mode: true,
            ..q
        },
        QuoteRules {
            quote_increment: "0",
            ..q
        },
        QuoteRules {
            quote_max_size: "39.99",
            ..q
        },
    ] {
        assert!(plan(P::Btc, "40", bad).is_err());
    }
}

#[test]
fn refuses_passive_restrictions_and_stale_books() {
    let mut s = snapshot(P::Btc);
    let buy = |s: &Snapshot| check(P::Btc, "40", rules(P::Btc), s);
    s.product.post_only = true;
    assert!(buy(&s).is_err());
    s.product.post_only = false;
    s.product.limit_only = true;
    assert!(buy(&s).is_err());
    s.product.limit_only = false;
    s.book.venue_time_ms = 1;
    assert!(buy(&s).is_err());
}

#[test]
fn quote_grid_is_independent_of_price_ticks() {
    let q = QuoteRules {
        quote_increment: "0.03",
        ..rules(P::Eth)
    };
    assert!(plan(P::Eth, "1.53", q).is_ok());
    assert!(plan(P::Eth, "1.55", q).is_err());
    let fine = QuoteRules {
        quote_increment: "0.000000000000000001",
        ..q
    };
    assert!(plan(P::Eth, "1000", fine).is_ok());
}

#[test]
fn reject_fee_inclusive_or_unexplained_costs() {
    let b = plan(P::Btc, "40", rules(P::Btc)).unwrap();
    let check = |gross, fee, total| b.check_cost("BTC-USD", "USD", gross, fee, total);
    assert!(check("40", "0.4", "40.40").is_ok());
    assert!(check("40", "0", "40").is_ok());
    assert!(check("39.60", "0.40", "40").is_err());
    assert!(check("40", "0.1", "40").is_err());
    assert!(check("40", "", "40").is_err());
    assert!(check("40", "0.400000000000000001", "40.400000000000000001").is_err());
    assert!(b.check_cost("BTC-USD", "USDC", "40", "0", "40").is_err());
    assert!(b.check_cost("ETH-USD", "USD", "40", "0", "40").is_err());
}

#[test]
fn cent_rounding_is_only_for_funding() {
    let b = plan(P::Eth, "1.51", rules(P::Eth)).unwrap();
    assert_eq!(b.modeled_debit_cents(), 153);
    assert!(
        b.check_cost("ETH-USD", "USD", "1.51", "0.0151", "1.5251")
            .is_ok()
    );
    assert!(
        b.check_cost("ETH-USD", "USD", "1.51", "0.02", "1.53")
            .is_err()
    );
}

#[test]
fn never_double_count_usd_or_fall_back_to_usdc() {
    let pair = [
        plan(P::Btc, "40", rules(P::Btc)).unwrap(),
        plan(P::Eth, "50", rules(P::Eth)).unwrap(),
    ];
    let usd = BalanceEvidence {
        portfolio_id: ID.into(),
        currency: "USD".into(),
        available: "90.90".into(),
        held: "0".into(),
    };
    let mut rows = [
        usd.clone(),
        BalanceEvidence {
            currency: "USDC".into(),
            ..usd.clone()
        },
    ];
    assert_eq!(check_funding(&pair, ID, &rows).unwrap(), 9090);
    assert!(check_funding(&[], ID, &rows).is_err());
    assert!(check_funding(&pair, ID, &rows[1..]).is_err());
    assert!(check_funding(&pair, ID, &[usd.clone(), usd.clone()]).is_err());
    assert!(check_funding(&pair, "11111111-1111-4111-8111-111111111112", &rows).is_err());
    rows[0].held = "0.01".into();
    assert!(check_funding(&pair, ID, &rows).is_err());
    rows[0].held = "0".into();
    rows[0].available = "90.899999999999999999".into();
    assert!(check_funding(&pair, ID, &rows).is_err());
}
