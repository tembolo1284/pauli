#[path = "../examples/support/eth_fixture.rs"]
mod f;

use pauli_intent::{budget::OfflineBudget, market::sell::SellPolicy};
use pauli_riskrt_demo::eth_binding::{
    Controls, ETH_FIXTURE_PORTFOLIO, FreshEvidence, Proposal, consume, inspect, reserve,
};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_crypto::{Asset, Policy, Snapshot};
use riskrt_pauli::durable::DurableReviewer;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

struct Lab {
    root: PathBuf,
    lease: PortfolioLease,
}
impl Lab {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "pauli-eth-binding-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let lease = PortfolioLease::acquire(&root, ETH_FIXTURE_PORTFOLIO).unwrap();
        Self { root, lease }
    }
    fn create(&self) -> DurableReviewer {
        DurableReviewer::create(self.root.join("test.riskj"), ETH_FIXTURE_PORTFOLIO, 16).unwrap()
    }
    fn recover(&self) -> DurableReviewer {
        DurableReviewer::recover(self.root.join("test.riskj"), ETH_FIXTURE_PORTFOLIO).unwrap()
    }
    fn bytes(&self) -> Vec<u8> {
        fs::read(self.root.join("test.riskj")).unwrap()
    }
}
impl Drop for Lab {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

fn p(kind: &str) -> Proposal {
    f::propose(
        "logical",
        &f::market(f::NOW),
        &f::inventory(f::NOW),
        f::controls(kind).unwrap(),
    )
    .unwrap()
}
fn consume_fresh(
    p: &Proposal,
    lab: &Lab,
    r: &mut DurableReviewer,
    policy: &Policy,
    snapshot: &Snapshot,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    consume(
        p,
        r,
        &lab.lease,
        policy,
        snapshot,
        FreshEvidence {
            market: &f::market(f::FRESH),
            inventory: &f::inventory(f::FRESH),
            now_ms: f::FRESH,
        },
    )
}

#[test]
fn all_four_policies_reserve_exactly_and_recover_without_release() {
    for (kind, ticks, lots, cents, cash, sell) in [
        ("passive-buy", 69_945, 7_076, 4_950, 5_000, 0),
        ("ioc-buy", 70_024, 3_534, 2_475, 2_500, 0),
        ("passive-sell", 70_039, 2_000, 1_401, 0, 2_000),
        ("ioc-sell", 69_981, 2_000, 1_400, 0, 2_000),
    ] {
        let lab = Lab::new();
        let proposal = p(kind);
        let (policy, snapshot) = f::risk();
        let mut r = lab.create();
        let reserved = reserve(&proposal, &mut r, &lab.lease, &policy, &snapshot, f::NOW).unwrap();
        let order = r.registry().active().unwrap().order();
        assert_eq!(order.limit_ticks, ticks);
        assert_eq!(order.lots, lots);
        assert_eq!(order.asset, Asset::Eth);
        assert_eq!(order.units, f::ETH);
        assert_eq!(reserved["limit_notional_cents"], cents);
        assert_eq!(reserved["reserved_usd_cents"], cash);
        assert_eq!(reserved["reserved_sell_lots"], sell);
        assert_eq!(
            reserved["pending_buy_lots"],
            if sell == 0 { lots } else { 0 }
        );
        assert_eq!(
            reserved["projected_position_lots"],
            if sell == 0 {
                10_001 + lots
            } else {
                10_001 - lots
            }
        );
        let before = lab.bytes();
        assert!(reserve(&proposal, &mut r, &lab.lease, &policy, &snapshot, f::NOW).is_err());
        assert_eq!(lab.bytes(), before);
        drop(r);
        let mut r = lab.recover();
        assert_eq!(inspect(&proposal, &r, &lab.lease).unwrap(), reserved);
        let consumed = consume_fresh(&proposal, &lab, &mut r, &policy, &snapshot).unwrap();
        assert_eq!(consumed["risk_state"], "Consumed");
        assert_eq!(consumed["hold_retained"], true);
        for k in [
            "submission_requests",
            "ledger_postings",
            "reservation_releases",
        ] {
            assert_eq!(consumed[k], 0);
        }
        assert_eq!(consumed["trading_authorized"], false);
        let before = lab.bytes();
        assert!(consume_fresh(&proposal, &lab, &mut r, &policy, &snapshot).is_err());
        drop(r);
        let r = lab.recover();
        assert_eq!(inspect(&proposal, &r, &lab.lease).unwrap(), consumed);
        assert_eq!(lab.bytes(), before);
    }
}

#[test]
fn bad_risk_inputs_never_create_reservation() {
    let lab = Lab::new();
    let mut reviewer = lab.create();
    let proposal = p("passive-buy");
    let (policy, snapshot) = f::risk();
    let before = lab.bytes();
    let mut no_cash = snapshot.clone();
    no_cash.available_usd_cents = 4_999;
    let mut wrong_grid = policy.clone();
    wrong_grid.products.get_mut(&Asset::Eth).unwrap().units = f::BTC;
    let mut wrong_inventory = snapshot.clone();
    wrong_inventory
        .assets
        .get_mut(&Asset::Eth)
        .unwrap()
        .available_lots += 1;
    let mut wrong_fee = policy.clone();
    wrong_fee.fee_buffer_bps = 99;
    let mut gross = policy.clone();
    gross.max_gross_position_cents = 10_000;
    let mut wrong_portfolio = policy.clone();
    wrong_portfolio.portfolio_id = "wrong".into();
    for (policy, snapshot) in [
        (&policy, &no_cash),
        (&wrong_grid, &snapshot),
        (&policy, &wrong_inventory),
        (&wrong_fee, &snapshot),
        (&gross, &snapshot),
        (&wrong_portfolio, &snapshot),
    ] {
        assert!(
            reserve(
                &proposal,
                &mut reviewer,
                &lab.lease,
                policy,
                snapshot,
                f::NOW
            )
            .is_err()
        );
        assert_eq!(lab.bytes(), before);
    }
    assert!(reviewer.registry().active().is_none());
}

#[test]
fn ambiguous_or_changed_consumption_cannot_mutate_hold() {
    let lab = Lab::new();
    let mut r = lab.create();
    let proposal = p("passive-sell");
    let (policy, snapshot) = f::risk();
    let receipt = reserve(&proposal, &mut r, &lab.lease, &policy, &snapshot, f::NOW).unwrap();
    let before = lab.bytes();
    let mut moved = f::market(f::FRESH);
    moved.book.bid_price = "3500.05".into();
    let mut shifted_depth = f::market(f::FRESH);
    shifted_depth.book.bid_size = "0.003004".into();
    let mut other_grid = f::market(f::FRESH);
    other_grid.product.price_increment = "0.01".into();
    let mut dust = f::inventory(f::FRESH);
    dust.available_base = "0.010000".into();
    for (market, inventory, now) in [
        (f::market(f::NOW), f::inventory(f::NOW), f::NOW),
        (moved, f::inventory(f::FRESH), f::FRESH),
        (shifted_depth, f::inventory(f::FRESH), f::FRESH),
        (other_grid, f::inventory(f::FRESH), f::FRESH),
        (f::market(f::FRESH), dust, f::FRESH),
        (f::market(f::FRESH), f::inventory(f::NOW), f::FRESH),
        (f::market(f::FRESH), f::inventory(f::FRESH), f::NOW + 10_000),
    ] {
        assert!(
            consume(
                &proposal,
                &mut r,
                &lab.lease,
                &policy,
                &snapshot,
                FreshEvidence {
                    market: &market,
                    inventory: &inventory,
                    now_ms: now
                }
            )
            .is_err()
        );
        assert_eq!(lab.bytes(), before);
    }
    let mut changed = snapshot.clone();
    changed.version += 1;
    assert!(consume_fresh(&proposal, &lab, &mut r, &policy, &changed).is_err());
    assert!(inspect(&p("ioc-sell"), &r, &lab.lease).is_err());
    assert_eq!(inspect(&proposal, &r, &lab.lease).unwrap(), receipt);
    assert_eq!(lab.bytes(), before);
}

#[test]
fn wrong_asset_dust_and_fixture_grid_are_refused_before_risk() {
    let market = f::market(f::NOW);
    let inventory = f::inventory(f::NOW);
    let mut wrong = inventory.clone();
    wrong.product_id = "BTC-USD".into();
    wrong.base_currency = "BTC".into();
    assert!(
        f::propose(
            "logical",
            &market,
            &wrong,
            f::controls("passive-buy").unwrap()
        )
        .is_err()
    );
    let mut changed = market.clone();
    changed.product.base_increment = "0.000001".into();
    assert!(
        f::propose(
            "logical",
            &changed,
            &inventory,
            f::controls("ioc-buy").unwrap()
        )
        .is_err()
    );
    for size in ["0.010001", "0.010002", "0.000002"] {
        let controls = Controls::Sell {
            size: size.into(),
            floor: "3400.00".into(),
            policy: SellPolicy::Passive { offset_bps: 0 },
        };
        assert!(f::propose("logical", &market, &inventory, controls).is_err());
    }
    let alternative = f::propose(
        "logical",
        &market,
        &inventory,
        Controls::PassiveBuy {
            budget: OfflineBudget::from_usd("49").unwrap(),
            offset_bps: 8,
            ceiling: "3550.00".into(),
        },
    )
    .unwrap();
    assert_ne!(alternative.fingerprint(), p("passive-buy").fingerprint());
    let lab = Lab::new();
    let mut r = lab.create();
    let (policy, snapshot) = f::risk();
    reserve(
        &p("passive-buy"),
        &mut r,
        &lab.lease,
        &policy,
        &snapshot,
        f::NOW,
    )
    .unwrap();
    let before = lab.bytes();
    assert!(inspect(&alternative, &r, &lab.lease).is_err());
    assert!(reserve(&alternative, &mut r, &lab.lease, &policy, &snapshot, f::NOW).is_err());
    assert_eq!(lab.bytes(), before);
}
