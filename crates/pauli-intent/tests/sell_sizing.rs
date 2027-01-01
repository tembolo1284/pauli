use pauli_coinbase::snapshots::ObservedProduct;
use pauli_intent::{
    IntentError,
    decimal::ExactDecimal as D,
    ioc_preview::POLICY,
    market::{
        ioc::Snapshot,
        sell::InventoryObservation,
        spot_policy::{
            SpotPlanning,
            sell_sizing::{
                SellSizing,
                SellStyle::{self, *},
            },
        },
    },
    spot_contract::{SpotContract, SpotProduct as P},
};

struct Case {
    snap: Snapshot,
    inventory: InventoryObservation,
    rules: ObservedProduct,
}
fn case(p: P) -> Case {
    let (s, i) = match p {
        P::Btc => (
            include_str!("../fixtures/btc-ioc.json"),
            include_str!("../fixtures/btc-sell-inventory.json"),
        ),
        P::Eth => (
            include_str!("../fixtures/eth-spot-contract.json"),
            include_str!("../fixtures/eth-sell-inventory.json"),
        ),
        _ => unreachable!(),
    };
    let s: Snapshot = serde_json::from_str(s).unwrap();
    let r = ObservedProduct {
        product: s.product.clone(),
        base_max_size: "1".into(),
        quote_max_size: "1000".into(),
        view_only: false,
        auction_mode: false,
    };
    Case {
        snap: s,
        inventory: serde_json::from_str(i).unwrap(),
        rules: r,
    }
}
impl Case {
    fn size(&self, t: &str, k: SellStyle) -> Result<SellSizing, IntentError> {
        let c = SpotContract::from_public(
            P::parse(&self.snap.product.product_id)?,
            &self.snap.product,
        )?;
        SpotPlanning::new(&c, &self.snap, 1200, POLICY)?.size_sell(
            &self.rules,
            &self.inventory,
            t,
            k,
        )
    }
}

#[test]
fn independent_gross_targets() {
    for (p, min, ten, twenty, stock) in [
        (P::Btc, 2132, 21313, 42627, 150000),
        (P::Eth, 215, 1428, 2857, 5000),
    ] {
        let mut x = case(p);
        x.snap.book.bid_size = "0.01".into();
        for (t, n) in [("10.00", ten), ("20", twenty)] {
            for k in [PostOnlyAtAsk, MarketIoc] {
                let r = x.size(t, k).unwrap();
                assert_eq!((r.product, r.style, r.lots, r.minimum_lots), (p, k, n, min));
                assert_eq!(r.remaining_available_lots, stock - n);
                let b = &x.snap.book;
                let passive = k == PostOnlyAtAsk;
                let price = D::parse(if passive { &b.ask_price } else { &b.bid_price }).unwrap();
                assert_eq!(r.reference_usd, price);
                assert_eq!(r.limit_usd, passive.then_some(price));
                let unit = D::parse(&x.snap.product.base_increment)
                    .unwrap()
                    .checked_mul(price)
                    .unwrap();
                for (v, goal) in [
                    (r.estimated_gross_usd, r.target_usd),
                    (
                        D::parse(&x.snap.product.quote_min_size).unwrap(),
                        r.minimum_base.checked_mul(price).unwrap(),
                    ),
                ] {
                    assert!(v.compare(goal).unwrap().is_le());
                    assert!(v.checked_add(unit).unwrap().compare(goal).unwrap().is_gt());
                }
                println!(
                    "Synthetic {p:?} {k:?} | target {t} | base {} | gross {} | minimum base {}",
                    r.base, r.estimated_gross_usd, r.minimum_base
                );
            }
        }
    }
}

#[test]
fn market_requires_displayed_depth() {
    let mut x = case(P::Eth);
    assert!(x.size("20", MarketIoc).is_err());
    assert!(x.size("20", PostOnlyAtAsk).is_ok());
    x.snap.book.bid_size = "0.002856".into();
    assert!(x.size("10", MarketIoc).is_ok());
    x.snap.book.bid_size = "0.002854".into();
    assert!(x.size("10", MarketIoc).is_err());
}

#[test]
fn exact_and_unreachable_minimum() {
    let mut x = case(P::Btc);
    assert!(x.size("1", MarketIoc).is_err());
    x.snap.book.bid_price = "50000".into();
    x.snap.book.ask_price = "50000.01".into();
    let r = x.size("1", MarketIoc).unwrap();
    assert_eq!((r.lots, r.minimum_lots), (2000, 2000));
    assert_eq!(r.estimated_gross_usd, r.target_usd);
    assert!(x.size("1", PostOnlyAtAsk).is_err());
    x.snap.product.base_min_size = "0.000020001".into();
    x.rules.product = x.snap.product.clone();
    assert!(x.size("1", MarketIoc).is_err());
    assert_eq!(x.size("10", MarketIoc).unwrap().minimum_lots, 2001);
}

#[test]
fn inventory_dust_and_scope() {
    for k in [PostOnlyAtAsk, MarketIoc] {
        let mut x = case(P::Btc);
        x.inventory.available_base = "0.0002131299".into();
        assert!(x.size("10", k).is_err());
        x.inventory.available_base = "0.00021313".into();
        assert_eq!(x.size("10", k).unwrap().remaining_available_lots, 0);
        x.inventory.settled_base = "0.0002".into();
        assert!(x.size("10", k).is_err());
        x.inventory = case(P::Eth).inventory;
        assert!(x.size("10", k).is_err());
        x.inventory = case(P::Btc).inventory;
        x.inventory.complete_and_idle = false;
        assert!(x.size("10", k).is_err());
        x.inventory.complete_and_idle = true;
        x.inventory.observed_at_ms = 1201;
        assert!(x.size("10", k).is_err());
    }
}

#[test]
fn flags_scope_and_maxima() {
    let mut x = case(P::Btc);
    x.snap.product.post_only = true;
    x.rules.product = x.snap.product.clone();
    assert!(x.size("10", MarketIoc).is_err());
    assert!(x.size("10", PostOnlyAtAsk).is_ok());
    for k in [PostOnlyAtAsk, MarketIoc] {
        for f in [0, 1, 2, 3, 4, 5, 6] {
            let mut x = case(P::Btc);
            match f {
                0 => x.rules.view_only = true,
                1 => x.rules.auction_mode = true,
                2 => x.rules = case(P::Eth).rules,
                3 => x.rules.base_max_size = "0.00021312".into(),
                4 => x.rules.quote_max_size = "9.99".into(),
                5 => x.snap.book.received_at_ms = 1201,
                _ => x.snap.book.venue_time_ms = 4000,
            }
            assert!(x.size("10", k).is_err());
        }
    }
}

#[test]
fn malformed_targets_and_overflow() {
    let mut x = case(P::Btc);
    for t in [
        "0",
        "-1",
        "1.",
        "10.001",
        "1e1",
        "1000.01",
        "NaN",
        "18446744073709551616",
    ] {
        assert!(x.size(t, MarketIoc).is_err());
    }
    x.snap.product.quote_min_size = u128::MAX.to_string();
    x.rules.product = x.snap.product.clone();
    assert!(x.size("10", MarketIoc).is_err());
}

#[test]
fn independent_integer_oracle() {
    for (p, scale, ask, bid, min) in [
        (P::Btc, 100000000u64, 4691800, 4691799, 100),
        (P::Eth, 500000, 350015, 350010, 150),
    ] {
        let mut x = case(p);
        x.snap.book.bid_size = "0.01".into();
        for (k, price) in [(MarketIoc, bid), (PostOnlyAtAsk, ask)] {
            for cents in 1..=2000 {
                let n = cents * scale / price;
                let result = x.size(&format!("{}.{:02}", cents / 100, cents % 100), k);
                if n * price < min * scale {
                    assert!(result.is_err());
                } else {
                    assert_eq!(result.unwrap().lots, n);
                }
            }
        }
    }
}

#[test]
fn another_sell_needs_free_inventory() {
    let mut x = case(P::Btc);
    x.inventory.available_base = "0.0003".into();
    let first = x.size("10", PostOnlyAtAsk).unwrap();
    x.inventory.complete_and_idle = false;
    assert!(x.size("10", MarketIoc).is_err());
    x.inventory.complete_and_idle = true;
    x.inventory.available_base = D::parse(&x.inventory.available_base)
        .unwrap()
        .checked_sub(first.base)
        .unwrap()
        .to_string();
    assert!(x.size("10", MarketIoc).is_err());
}

mod previews {
    use super::*;
    use pauli_intent::market::spot_policy::sell_diagnostic::{
        Estimate, Relation::*, SellDiagnostic,
    };
    use serde_json::{Value, json};
    const ID: &str = "11111111-1111-4111-8111-111111111111";

    fn plan(x: &Case, k: SellStyle, id: &str) -> Result<SellDiagnostic, IntentError> {
        let c = SpotContract::from_public(P::parse(&x.snap.product.product_id)?, &x.snap.product)?;
        SpotPlanning::new(&c, &x.snap, 1200, POLICY)?.sell_diagnostic(&x.rules, &x.inventory, k, id)
    }

    fn sample(d: &SellDiagnostic) -> Value {
        let s = d.sizing();
        let fee = if s.limit_usd.is_some() {
            "0.02"
        } else {
            "0.07"
        };
        let net = s
            .estimated_gross_usd
            .checked_sub(D::parse(fee).unwrap())
            .unwrap();
        json!({"preview_id":"synthetic","is_max":false,"errs":[],"warning":[],
        "product_id":s.product.product_id(),"side":"SELL","base_size":s.base.to_string(),
        "est_average_filled_price":s.reference_usd.to_string(),"quote_size":s.estimated_gross_usd.to_string(),
        "commission_total":fee,"order_total":net.to_string()})
    }

    fn check(d: &SellDiagnostic, v: &Value) -> Option<Estimate> {
        let o = d.probe().fixture(v.to_string().as_bytes()).ok()?;
        d.inspect(&o).ok()
    }

    #[test]
    fn four_ten_dollar_previews() {
        for (p, base, ask) in [
            (P::Btc, "0.00021313", "46918.00"),
            (P::Eth, "0.002856", "3500.15"),
        ] {
            for k in [MarketIoc, PostOnlyAtAsk] {
                let d = plan(&case(p), k, ID).unwrap();
                let cfg = match k {
                    MarketIoc => json!({"market_market_ioc":{"base_size":base}}),
                    PostOnlyAtAsk => {
                        json!({"limit_limit_gtc":{"base_size":base,"limit_price":ask,"post_only":true}})
                    }
                };
                assert_eq!(
                    serde_json::to_value(d.probe()).unwrap(),
                    json!({"product_id":p.product_id(),"side":"SELL","order_configuration":cfg})
                );
                assert_eq!(d.sizing().target_usd, D::parse("10").unwrap());
                let r = check(&d, &sample(&d)).unwrap();
                assert!(r.fixture);
                assert_eq!(r.relation, TotalPlusFeeEqualsGross);
                assert_eq!(
                    r.estimated_net().unwrap().checked_add(r.fee).unwrap(),
                    r.gross
                );
                println!(
                    "Synthetic {p:?} {k:?} | base {base} | gross {} | fee {} | net {}",
                    r.gross, r.fee, r.total
                );
            }
        }
    }

    #[test]
    fn separate_decisions_are_not_interchangeable() {
        let d = plan(&case(P::Btc), MarketIoc, ID).unwrap();
        let o = d
            .probe()
            .fixture(sample(&d).to_string().as_bytes())
            .unwrap();
        for other in [
            plan(&case(P::Btc), MarketIoc, ID),
            plan(&case(P::Btc), PostOnlyAtAsk, ID),
            plan(&case(P::Eth), MarketIoc, ID),
            plan(
                &case(P::Btc),
                MarketIoc,
                "22222222-2222-4222-8222-222222222222",
            ),
        ] {
            assert!(other.unwrap().inspect(&o).is_err());
        }
    }

    #[test]
    fn sizing_is_rechecked() {
        let mut x = case(P::Eth);
        assert!(plan(&x, MarketIoc, "bad").is_err());
        x.snap.book.bid_size = "0.000002".into();
        assert!(plan(&x, MarketIoc, ID).is_err());
        assert!(plan(&x, PostOnlyAtAsk, ID).is_ok());
        x.inventory.complete_and_idle = false;
        assert!(plan(&x, PostOnlyAtAsk, ID).is_err());
        x.inventory.complete_and_idle = true;
        x.inventory.available_base = "0.0001".into();
        assert!(plan(&x, PostOnlyAtAsk, ID).is_err());
    }

    #[test]
    fn unclean_or_partial_replies_fail() {
        let d = plan(&case(P::Eth), PostOnlyAtAsk, ID).unwrap();
        for (k, v) in [
            ("product_id", json!("BTC-USD")),
            ("side", json!("BUY")),
            ("errs", json!(["bad"])),
            ("warning", json!(["warn"])),
            ("is_max", json!(true)),
            ("preview_id", json!(" ")),
            ("preview_id", json!("x".repeat(129))),
            ("base_size", json!("0.002854")),
            ("est_average_filled_price", json!("3500.10")),
            ("quote_size", json!("0")),
            ("commission_total", json!("0.1")),
            ("order_total", json!("0")),
        ] {
            let mut r = sample(&d);
            r[k] = v;
            assert!(check(&d, &r).is_none(), "{k}");
        }
    }

    #[test]
    fn missing_or_duplicate_fields_fail() {
        let d = plan(&case(P::Btc), MarketIoc, ID).unwrap();
        for k in [
            "errs",
            "warning",
            "preview_id",
            "is_max",
            "base_size",
            "quote_size",
            "commission_total",
            "order_total",
            "est_average_filled_price",
        ] {
            let mut r = sample(&d);
            r.as_object_mut().unwrap().remove(k);
            assert!(check(&d, &r).is_none(), "{k}");
        }
        let mut r = sample(&d);
        r["errors"] = json!([]);
        assert!(check(&d, &r).is_none());
        assert!(d.probe().fixture(&vec![b' '; 1048577]).is_err());
    }

    #[test]
    fn no_net_from_ambiguous_totals() {
        let d = plan(&case(P::Btc), MarketIoc, ID).unwrap();
        let mut r = sample(&d);
        r["order_total"] = r["quote_size"].clone();
        let e = check(&d, &r).unwrap();
        assert_eq!(e.relation, TotalEqualsGross);
        assert_eq!(e.estimated_net(), None);
        for (k, x) in [
            ("quote_size", "9.999631208700000001"),
            ("commission_total", "0"),
            ("order_total", "9.929631208700000001"),
        ] {
            let mut r = sample(&d);
            r[k] = json!(x);
            let e = check(&d, &r).unwrap();
            assert_eq!(e.relation, Inconclusive);
            assert_eq!(e.estimated_net(), None);
        }
    }

    #[test]
    fn market_uses_observed_average_and_exact_fee_bounds() {
        let d = plan(&case(P::Btc), MarketIoc, ID).unwrap();
        let mut r = sample(&d);
        r["est_average_filled_price"] = json!("46000");
        r["quote_size"] = json!("9.80398");
        r["commission_total"] = json!("0.0980398");
        r["order_total"] = json!("9.7059402");
        let e = check(&d, &r).unwrap();
        assert_eq!(e.estimated_net(), Some(D::parse("9.7059402").unwrap()));
        let raw = r
            .to_string()
            .replace("\"0.0980398\"", "0.098039800000000001");
        assert!(
            d.inspect(&d.probe().fixture(raw.as_bytes()).unwrap())
                .is_err()
        );
    }

    #[test]
    fn spread_changes_whole_lot_size() {
        let mut x = case(P::Btc);
        x.snap.book.bid_price = "49999.99".into();
        x.snap.book.ask_price = "50000.01".into();
        for (style, key, size) in [
            (PostOnlyAtAsk, "limit_limit_gtc", "0.00019999"),
            (MarketIoc, "market_market_ioc", "0.00020000"),
        ] {
            let d = plan(&x, style, ID).unwrap();
            let wire = serde_json::to_value(d.probe()).unwrap();
            assert_eq!(wire["order_configuration"][key]["base_size"], size);
            assert!(check(&d, &sample(&d)).unwrap().estimated_net().is_some());
        }
    }

    #[test]
    fn synthetic_btc_fee_deductions() {
        let mut x = case(P::Btc);
        x.snap.book.ask_price = "50000.00".into();
        x.snap.book.bid_price = "49999.99".into();
        for (k, bps) in [(PostOnlyAtAsk, 50), (MarketIoc, 90)] {
            let d = plan(&x, k, ID).unwrap();
            let gross = d.sizing().estimated_gross_usd;
            let fee = gross.with_buffer(bps).unwrap().checked_sub(gross).unwrap();
            let net = gross.checked_sub(fee).unwrap();
            let mut reply = sample(&d);
            reply["commission_total"] = json!(fee.to_string());
            reply["order_total"] = json!(net.to_string());
            assert_eq!(check(&d, &reply).unwrap().estimated_net(), Some(net));
            reply["order_total"] = json!(
                net.checked_add(D::parse("0.000000000000000001").unwrap())
                    .unwrap()
                    .to_string()
            );
            assert_eq!(check(&d, &reply).unwrap().estimated_net(), None);
        }
    }
}
