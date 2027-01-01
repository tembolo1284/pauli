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

use pauli_intent::market_preview::Pattern::*;
use serde_json::{Value, json};

fn sample() -> Value {
    json!({"preview_id":"fictional","is_max":false,"errs":[],"warning":[],
        "quote_size":"40","base_size":"0.001","est_average_filled_price":"40000",
        "order_total":"40.20","commission_total":"0.20"})
}

#[test]
fn market_probe_body_is_quote_only() {
    for (p, usd) in [(P::Btc, "40.00"), (P::Eth, "50.00")] {
        let b = plan(p, usd, rules(p)).unwrap();
        let probe = b.probe(ID).unwrap();
        assert_eq!(
            serde_json::to_value(&probe).unwrap(),
            json!({
                "product_id":p.product_id(),"side":"BUY",
                "order_configuration":{"market_market_ioc":{"quote_size":usd}}
            })
        );
        assert!(b.probe("bad").is_err());
    }
    for (p, x) in [(P::Eth, "40"), (P::Btc, "50"), (P::Btc, "40.01")] {
        assert!(plan(p, x, rules(p)).unwrap().probe(ID).is_err());
    }
}

#[test]
fn commission_relationships_are_observations_only() {
    let btc = plan(P::Btc, "40", rules(P::Btc)).unwrap();
    let probe = btc.probe(ID).unwrap();
    let read = |v: &Value| {
        let o = probe.fixture(v.to_string().as_bytes()).unwrap();
        assert!(o.is_fixture());
        btc.diagnose(ID, &o).unwrap()
    };
    let mut v = sample();
    assert_eq!(read(&v), FeeAdded);
    v["order_total"] = json!("40");
    assert_eq!(read(&v), Inconclusive);
    v["base_size"] = json!("0.000995");
    assert_eq!(read(&v), FeeIncluded);
    v["quote_size"] = json!("39.80");
    assert_eq!(read(&v), FeeIncluded);
    v["base_size"] = json!("0.001");
    v["quote_size"] = json!("40");
    v["commission_total"] = json!("0");
    assert_eq!(read(&v), Inconclusive);
}

#[test]
fn reject_cross_scope_market_preview() {
    let b = plan(P::Btc, "40", rules(P::Btc)).unwrap();
    let probe = b.probe(ID).unwrap();
    let o = probe.fixture(sample().to_string().as_bytes()).unwrap();
    let eth = plan(P::Eth, "50", rules(P::Eth)).unwrap();
    assert!(eth.diagnose(ID, &o).is_err());
    assert!(
        b.diagnose("11111111-1111-4111-8111-111111111112", &o)
            .is_err()
    );
    let wrong = plan(P::Btc, "40.01", rules(P::Btc)).unwrap();
    assert!(wrong.diagnose(ID, &o).is_err());
    let mut v = sample();
    v["base_size"] = json!("0.02");
    v["est_average_filled_price"] = json!("2500");
    v["order_total"] = json!("50.20");
    v["quote_size"] = json!("50");
    let q = eth.probe(ID).unwrap();
    let o = q.fixture(v.to_string().as_bytes()).unwrap();
    assert_eq!(eth.diagnose(ID, &o).unwrap(), FeeAdded);
}

#[test]
fn refuse_dirty_market_previews_and_preserve_digits() {
    let b = plan(P::Btc, "40", rules(P::Btc)).unwrap();
    let probe = b.probe(ID).unwrap();
    let rejects = |s: &str| match probe.fixture(s.as_bytes()) {
        Err(_) => true,
        Ok(o) => b.diagnose(ID, &o).is_err(),
    };
    for (key, bad) in [
        ("errs", json!(["error"])),
        ("warning", json!(["warn"])),
        ("preview_id", json!(" ")),
        ("is_max", json!(true)),
        ("base_size", json!("0")),
        ("commission_total", json!("1e-2")),
        ("order_total", json!(null)),
        ("side", json!("SELL")),
        ("product_id", json!("ETH-USD")),
    ] {
        let mut v = sample();
        v[key] = bad;
        assert!(rejects(&v.to_string()));
    }
    let mut v = sample();
    v.as_object_mut().unwrap().remove("warning");
    assert!(rejects(&v.to_string()));
    let s = sample().to_string();
    assert!(rejects(&s.replace("{", "{\"errs\":[],")));
    let raw = s
        .replace("\"0.20\"", "0.400000000000000001")
        .replace("\"40.20\"", "40.400000000000000001");
    let o = probe.fixture(raw.as_bytes()).unwrap();
    assert_eq!(
        o.reply().commission_total.as_deref(),
        Some("0.400000000000000001")
    );
    assert!(rejects(&raw));
}

fn rounded(q: &str, fee: &str, size: &str, price: &str, total: &str) -> Value {
    json!({"preview_id":"synthetic","is_max":false,"errs":[],"warning":[],
        "quote_size":q,"base_size":size,"est_average_filled_price":price,
        "order_total":total,"commission_total":fee})
}

#[test]
fn fee_hypotheses_leave_principal_and_cost_checks_exact() {
    for (p, usd, q, f, s, a, bps, model) in [
        (
            P::Btc,
            "40",
            "39.643211100099108",
            "0.356788899900891972",
            "0.001",
            "39643.21110009910801",
            90,
            "40.36",
        ),
        (
            P::Eth,
            "50",
            "49.554013875123885",
            "0.445986124876114965",
            "0.025",
            "1982.16055500495539",
            90,
            "50.45",
        ),
        (
            P::Btc,
            "40",
            "39.800995024875622",
            "0.199004975124378110",
            "0.001",
            "39800.995024875622",
            50,
            "40.2",
        ),
    ] {
        let b = plan(p, usd, rules(p)).unwrap();
        let probe = b.probe(ID).unwrap();
        let v = rounded(q, f, s, a, usd);
        let o = probe.fixture(v.to_string().as_bytes()).unwrap();
        assert_eq!(b.diagnose(ID, &o).unwrap(), Inconclusive);
        assert_eq!(
            b.test_inclusive_fee(ID, &o, bps)
                .unwrap()
                .unwrap()
                .to_string(),
            model
        );
        assert!(b.check_cost(p.product_id(), "USD", q, f, usd).is_err());
        assert!(plan(p, model, rules(p)).unwrap().probe(ID).is_err());
        for wrong in [0, bps - 1, bps + 1, 101, u32::MAX] {
            assert_eq!(b.test_inclusive_fee(ID, &o, wrong).unwrap(), None);
        }
        assert!(b.test_inclusive_fee("bad", &o, bps).is_err());
    }
}

#[test]
fn refuse_ties_drift_and_dirty_fee_evidence() {
    let b = plan(P::Btc, "40", rules(P::Btc)).unwrap();
    let probe = b.probe(ID).unwrap();
    let v = rounded(
        "39.643211100099108",
        "0.356788899900891972",
        "0.001",
        "39643.211100099108",
        "40",
    );
    let read = |v: &Value| {
        let o = probe.fixture(v.to_string().as_bytes()).unwrap();
        b.test_inclusive_fee(ID, &o, 90)
    };
    assert!(read(&v).unwrap().is_some());
    for (k, x) in [
        ("est_average_filled_price", "39643.2111000991085"),
        ("est_average_filled_price", "39643.2111000991075"),
        ("commission_total", "0.356788899900891973"),
        ("quote_size", "39.6432111000991081"),
        ("order_total", "40.000000000000000001"),
    ] {
        let mut bad = v.clone();
        bad[k] = json!(x);
        assert_eq!(read(&bad).unwrap(), None);
    }
    let shifted = rounded(
        "39.643211100099109",
        "0.356788899900891981",
        "0.001",
        "39643.211100099109",
        "40",
    );
    assert_eq!(read(&shifted).unwrap(), None);
    let mut bad = v;
    bad["warning"] = json!(["warning"]);
    assert!(read(&bad).is_err());
}

#[test]
fn adjusted_quotes_preserve_principal_and_funding() {
    for (p, x, w, wire, f, s, a) in [
        (P::Btc, "40", 4036, "40.36", "0.36", "0.001", "40000"),
        (P::Eth, "50", 5045, "50.45", "0.45", "0.025", "2000"),
    ] {
        let b = plan(p, x, rules(p)).unwrap();
        let probe = b.adjusted_probe(ID, w).unwrap();
        let original = b.probe(ID).unwrap();
        assert!(original.matches(p.product_id(), b.principal_cents(), ID));
        assert!(!probe.matches(p.product_id(), b.principal_cents(), ID));
        assert_eq!(
            serde_json::to_value(&probe).unwrap(),
            json!({"product_id":p.product_id(),"side":"BUY",
            "order_configuration":{"market_market_ioc":{"quote_size":wire}}})
        );
        let v = rounded(x, f, s, a, wire).to_string();
        let o = probe.fixture(v.as_bytes()).unwrap();
        assert!(o.is_fixture());
        assert_eq!(
            b.diagnose_adjusted(ID, w, &o).unwrap(),
            pauli_intent::market_preview::AdjustedEstimate::Exact
        );
        assert!(b.diagnose(ID, &o).is_err());
        assert!(
            b.diagnose_adjusted(ID, w, &original.fixture(v.as_bytes()).unwrap())
                .is_err()
        );
        assert!(
            b.diagnose_adjusted("11111111-1111-4111-8111-111111111112", w, &o)
                .is_err()
        );
        assert_eq!(
            b.modeled_debit_cents(),
            if p == P::Btc { 4040 } else { 5050 }
        );
    }
}

#[test]
fn adjusted_quote_checks_product_grid_and_ceiling() {
    let b = plan(P::Btc, "40", rules(P::Btc)).unwrap();
    for w in [0, 4000, 4035, 4037, 4040, 4041, 5045, u64::MAX] {
        assert!(b.adjusted_probe(ID, w).is_err());
    }
    assert!(b.adjusted_probe("bad", 4036).is_err());
    assert!(
        plan(P::Eth, "50", rules(P::Eth))
            .unwrap()
            .adjusted_probe(ID, 4036)
            .is_err()
    );
    assert!(
        plan(P::Btc, "40.01", rules(P::Btc))
            .unwrap()
            .adjusted_probe(ID, 4036)
            .is_err()
    );
    let mut q = rules(P::Btc);
    q.quote_increment = "0.05";
    assert!(
        plan(P::Btc, "40", q)
            .unwrap()
            .adjusted_probe(ID, 4036)
            .is_err()
    );
    q.quote_increment = "0.000000000000000001";
    q.quote_max_size = "40.359999999999999999";
    assert!(
        plan(P::Btc, "40", q)
            .unwrap()
            .adjusted_probe(ID, 4036)
            .is_err()
    );
    q.quote_max_size = "40.36";
    assert!(
        plan(P::Btc, "40", q)
            .unwrap()
            .adjusted_probe(ID, 4036)
            .is_ok()
    );
}

#[test]
fn adjusted_estimates_do_not_round_money() {
    let b = plan(P::Btc, "40", rules(P::Btc)).unwrap();
    let p = b.adjusted_probe(ID, 4036).unwrap();
    let read = |v: &Value| {
        let o = p.fixture(v.to_string().as_bytes()).unwrap();
        b.diagnose_adjusted(ID, 4036, &o)
    };
    let v = rounded("40", "0.36", "0.001", "40000.0000000000001", "40.36");
    assert_eq!(
        read(&v).unwrap(),
        pauli_intent::market_preview::AdjustedEstimate::RoundedAt15Places
    );
    for (k, x) in [
        ("est_average_filled_price", "40000.0000000000005"),
        ("est_average_filled_price", "39999.9999999999995"),
        ("quote_size", "39.999999999999999999"),
        ("commission_total", "0.360000000000000001"),
        ("order_total", "40.360000000000000001"),
        ("product_id", "ETH-USD"),
        ("side", "SELL"),
        ("preview_id", ""),
        ("base_size", "0"),
    ] {
        let mut bad = v.clone();
        bad[k] = json!(x);
        assert!(read(&bad).is_err(), "{k} {x}");
    }
    for bad in [
        rounded("40.36", "0.36", "0.001", "40360", "40.72"),
        rounded("40", "0.35", "0.001", "40000", "40.35"),
        rounded("39.99", "0.37", "0.001", "39990", "40.36"),
    ] {
        assert!(read(&bad).is_err());
    }
    let mut bad = v;
    bad["warning"] = json!(["warning"]);
    assert!(read(&bad).is_err());
}
