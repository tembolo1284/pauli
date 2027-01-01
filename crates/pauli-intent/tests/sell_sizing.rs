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
