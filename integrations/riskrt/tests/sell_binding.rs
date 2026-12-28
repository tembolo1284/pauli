#[path = "../examples/support/sell_fixture.rs"]
mod f;

use pauli_core::{ClientOrderId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce};
use pauli_intent::{identity::ExecutionIdentity, intent::OrderIntent, market::sell::SellPolicy};
use pauli_riskrt_demo::sell_binding::{
    FreshSellEvidence, SELL_FIXTURE_PORTFOLIO, SellProposal, consume, inspect, reserve,
};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_crypto::{Asset, Policy, Snapshot};
use riskrt_pauli::durable::{DurableReviewer, sell_fixture::normalize_sell_fixture};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

struct Lab(PathBuf);
impl Lab {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let p = std::env::temp_dir().join(format!(
                "pauli-sell-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        }
    }
    fn lease(&self) -> PortfolioLease {
        PortfolioLease::acquire(&self.0, SELL_FIXTURE_PORTFOLIO).unwrap()
    }
    fn create(&self) -> DurableReviewer {
        DurableReviewer::create(self.0.join("riskj"), SELL_FIXTURE_PORTFOLIO, 16).unwrap()
    }
    fn recover(&self) -> DurableReviewer {
        DurableReviewer::recover(self.0.join("riskj"), SELL_FIXTURE_PORTFOLIO).unwrap()
    }
    fn bytes(&self) -> Vec<u8> {
        fs::read(self.0.join("riskj")).unwrap()
    }
}
impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn ioc() -> SellPolicy {
    SellPolicy::Ioc { slippage_bps: 2 }
}
fn plan() -> SellProposal {
    f::propose("sell", ioc(), "0.001", "46000").unwrap()
}
fn spend(
    p: &SellProposal,
    r: &mut DurableReviewer,
    l: &PortfolioLease,
    policy: &Policy,
    snapshot: &Snapshot,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    consume(
        p,
        r,
        l,
        policy,
        snapshot,
        FreshSellEvidence {
            market: &f::market(f::FRESH_NOW),
            inventory: &f::inventory(f::FRESH_NOW),
            now_ms: f::FRESH_NOW,
        },
    )
}

#[test]
fn both_policies_hold_exact_lots_without_cash_and_recover_identically() {
    for (kind, limit, cents) in [
        (SellPolicy::Passive { offset_bps: 5 }, "46941.46", 4695),
        (ioc(), "46908.61", 4691),
    ] {
        let lab = Lab::new();
        let p = f::propose("sell", kind, "0.001", "46000").unwrap();
        let (policy, s) = f::risk();
        let l = lab.lease();
        let mut r = lab.create();
        let a = reserve(&p, &mut r, &l, &policy, &s, f::NOW).unwrap();
        assert_eq!(a["risk_state"], "Reserved");
        assert_eq!(a["plan"]["limit_usd"], limit);
        assert_eq!(a["risk_limit_notional_cents"], cents);
        assert_eq!(a["reserved_sell_lots"], 100_000);
        assert_eq!(a["reserved_usd_cents"], 0);
        assert_eq!(a["projected_position_lots"], 100_001);
        let before = lab.bytes();
        let other = f::propose("another", kind, "0.001", "46000").unwrap();
        assert!(reserve(&other, &mut r, &l, &policy, &s, f::NOW).is_err());
        assert_eq!(lab.bytes(), before);
        drop(r);
        let mut r = lab.recover();
        let rebuilt = f::propose("sell", kind, "0.001", "46000").unwrap();
        assert_eq!(inspect(&rebuilt, &r, &l).unwrap(), a);
        let b = spend(&rebuilt, &mut r, &l, &policy, &s).unwrap();
        assert_eq!(b["risk_state"], "Consumed");
        assert_eq!(b["reserved_sell_lots"], 100_000);
        assert_eq!(b["hold_retained"], true);
        for flag in ["venue_preview_verified", "trading_authorized"] {
            assert_eq!(b[flag], false);
        }
        for key in [
            "submission_requests",
            "ledger_postings",
            "reservation_releases",
        ] {
            assert_eq!(b[key], 0);
        }
        let before = lab.bytes();
        assert!(spend(&p, &mut r, &l, &policy, &s).is_err());
        assert!(r.registry().is_busy());
        drop(r);
        let r = lab.recover();
        assert_eq!(inspect(&rebuilt, &r, &l).unwrap(), b);
        assert_eq!(lab.bytes(), before);
    }
}

#[test]
fn independent_scope_inventory_limits_and_dust_must_agree() {
    let lab = Lab::new();
    let l = lab.lease();
    let mut r = lab.create();
    let p = plan();
    let before = lab.bytes();
    for change in [
        |p: &mut Policy, _: &mut Snapshot| p.enabled = false,
        |p: &mut Policy, _: &mut Snapshot| p.fee_buffer_bps = 99,
        |p: &mut Policy, _: &mut Snapshot| {
            p.products.get_mut(&Asset::Btc).unwrap().max_order_lots = 99_999
        },
        |_: &mut Policy, s: &mut Snapshot| {
            s.assets.get_mut(&Asset::Btc).unwrap().available_lots = 99_999
        },
        |_: &mut Policy, s: &mut Snapshot| {
            s.assets.get_mut(&Asset::Btc).unwrap().available_lots = 150_001
        },
        |_: &mut Policy, s: &mut Snapshot| {
            s.assets.get_mut(&Asset::Btc).unwrap().position_lots = 200_000
        },
        |_: &mut Policy, s: &mut Snapshot| s.complete_and_idle = false,
        |_: &mut Policy, s: &mut Snapshot| s.observed_at -= 1,
        |_: &mut Policy, s: &mut Snapshot| {
            s.assets.get_mut(&Asset::Btc).unwrap().mark_observed_at -= 10
        },
        |_: &mut Policy, s: &mut Snapshot| s.portfolio_id = "wrong".into(),
    ] {
        let (mut policy, mut s) = f::risk();
        change(&mut policy, &mut s);
        assert!(reserve(&p, &mut r, &l, &policy, &s, f::NOW).is_err());
        assert_eq!(lab.bytes(), before);
        assert!(!r.registry().is_busy());
    }
    assert!(f::propose("sell", ioc(), "0.00150001", "46000").is_err());
    let (policy, s) = f::risk();
    let p = f::propose("whole", ioc(), "0.00150000", "46915").unwrap();
    assert_eq!(
        reserve(&p, &mut r, &l, &policy, &s, f::NOW).unwrap()["reserved_sell_lots"],
        150_000
    );
}

#[test]
fn changed_identity_and_fresh_evidence_fail_without_journal_writes() {
    let lab = Lab::new();
    let l = lab.lease();
    let mut r = lab.create();
    let p = plan();
    let (policy, s) = f::risk();
    reserve(&p, &mut r, &l, &policy, &s, f::NOW).unwrap();
    let before = lab.bytes();
    let altered = f::propose("sell", ioc(), "0.001", "45000").unwrap();
    assert_eq!(altered.plan().limit_ticks, p.plan().limit_ticks);
    assert_ne!(altered.fingerprint(), p.fingerprint());
    assert!(spend(&altered, &mut r, &l, &policy, &s).is_err());
    let mut changed = s.clone();
    changed.version += 1;
    assert!(spend(&p, &mut r, &l, &policy, &changed).is_err());
    let mut changed_policy = policy.clone();
    changed_policy.version += 1;
    assert!(spend(&p, &mut r, &l, &changed_policy, &s).is_err());
    type EvidenceChange = fn(
        &mut pauli_intent::market::ioc::Snapshot,
        &mut pauli_intent::market::sell::InventoryObservation,
    );
    let changes: [EvidenceChange; 8] = [
        |m: &mut pauli_intent::market::ioc::Snapshot,
         _: &mut pauli_intent::market::sell::InventoryObservation| {
            m.book.bid_price = "46917.98".into()
        },
        |m, _| m.product.quote_min_size = "2".into(),
        |m, _| m.book.requested_at_ms -= 1000,
        |_, i| i.observed_at_ms -= 1000,
        |_, i| i.observed_at_ms += 1000,
        |_, i| i.complete_and_idle = false,
        |_, i| i.available_base = "0.001500008".into(),
        |_, i| i.settled_base = "0.002000008".into(),
    ];
    for change in changes {
        let mut m = f::market(f::FRESH_NOW);
        let mut i = f::inventory(f::FRESH_NOW);
        change(&mut m, &mut i);
        assert!(
            consume(
                &p,
                &mut r,
                &l,
                &policy,
                &s,
                FreshSellEvidence {
                    market: &m,
                    inventory: &i,
                    now_ms: f::FRESH_NOW
                }
            )
            .is_err()
        );
        assert_eq!(lab.bytes(), before);
    }
    let expired = f::NOW + 6000;
    assert!(
        consume(
            &p,
            &mut r,
            &l,
            &policy,
            &s,
            FreshSellEvidence {
                market: &f::market(expired),
                inventory: &f::inventory(expired),
                now_ms: expired
            }
        )
        .is_err()
    );
    assert_eq!(lab.bytes(), before);
    assert_eq!(inspect(&p, &r, &l).unwrap()["risk_state"], "Reserved");
}

#[test]
fn fixture_adapter_refuses_buy_wrong_scope_and_wrong_instruction_or_grid() {
    let original = f::market(f::NOW);
    let make = |side, tif, post, portfolio, price_increment: &str| {
        let mut m = original.clone();
        m.product.price_increment = price_increment.into();
        let spec = m.product.instrument_spec().unwrap();
        OrderIntent::new(
            ExecutionIdentity::new("proposal", "leg", portfolio).unwrap(),
            NewOrder::new(
                ClientOrderId::new("order").unwrap(),
                spec.id().clone(),
                side,
                Quantity::new(100_000).unwrap(),
                OrderKind::Limit {
                    price: PriceTicks::new(4_691_800).unwrap(),
                },
                tif,
            ),
            spec,
            post,
        )
    };
    for (side, tif, post, portfolio, tick) in [
        (
            Side::Buy,
            TimeInForce::ImmediateOrCancel,
            false,
            SELL_FIXTURE_PORTFOLIO,
            "0.01",
        ),
        (
            Side::Sell,
            TimeInForce::GoodTillCancelled,
            false,
            SELL_FIXTURE_PORTFOLIO,
            "0.01",
        ),
        (
            Side::Sell,
            TimeInForce::ImmediateOrCancel,
            true,
            SELL_FIXTURE_PORTFOLIO,
            "0.01",
        ),
        (
            Side::Sell,
            TimeInForce::ImmediateOrCancel,
            false,
            SELL_FIXTURE_PORTFOLIO,
            "0.001",
        ),
        (
            Side::Sell,
            TimeInForce::ImmediateOrCancel,
            false,
            "33333333-3333-3333-3333-333333333333",
            "0.01",
        ),
    ] {
        if let Ok(intent) = make(side, tif, post, portfolio, tick) {
            assert!(normalize_sell_fixture(&intent).is_err());
        }
    }
    let intent = make(
        Side::Sell,
        TimeInForce::ImmediateOrCancel,
        false,
        SELL_FIXTURE_PORTFOLIO,
        "0.01",
    )
    .unwrap();
    assert_eq!(normalize_sell_fixture(&intent).unwrap().lots, 100_000);
}

#[test]
fn riskrt_itself_rejects_insufficient_inventory_and_multileg_context() {
    use riskrt_pauli::{ReviewContext, ReviewPurpose};
    let lab = Lab::new();
    let _lease = lab.lease();
    let mut r = lab.create();
    let (policy, mut s) = f::risk();
    s.assets.get_mut(&Asset::Btc).unwrap().available_lots = 99_999;
    let spec = f::market(f::NOW).product.instrument_spec().unwrap();
    let intent = OrderIntent::new(
        ExecutionIdentity::new("proposal", "leg", SELL_FIXTURE_PORTFOLIO).unwrap(),
        NewOrder::new(
            ClientOrderId::new("order").unwrap(),
            spec.id().clone(),
            Side::Sell,
            Quantity::new(100_000).unwrap(),
            OrderKind::Limit {
                price: PriceTicks::new(4_691_800).unwrap(),
            },
            TimeInForce::ImmediateOrCancel,
        ),
        spec,
        false,
    )
    .unwrap();
    let context = ReviewContext {
        purpose: ReviewPurpose::StandaloneSpot,
        proposal_id: "proposal",
        leg_id: "leg",
        valid_until: f::NOW / 1000 + 5,
        approval_ttl_seconds: 5,
    };
    let before = lab.bytes();
    let err = r
        .reserve_sell_fixture(
            &policy,
            &s,
            context,
            &intent,
            ClientOrderId::new("approval").unwrap(),
            f::NOW / 1000,
        )
        .unwrap_err();
    assert!(err.to_string().contains("InsufficientInventory"), "{err}");
    let (_, s) = f::risk();
    assert!(
        r.reserve_sell_fixture(
            &policy,
            &s,
            ReviewContext {
                purpose: ReviewPurpose::MultiLeg,
                ..context
            },
            &intent,
            ClientOrderId::new("approval").unwrap(),
            f::NOW / 1000
        )
        .is_err()
    );
    assert_eq!(lab.bytes(), before);
    assert!(!r.registry().is_busy());
}
