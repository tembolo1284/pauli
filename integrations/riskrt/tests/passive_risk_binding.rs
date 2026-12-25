#[path = "../examples/support/policy_fixture.rs"]
mod fixture;

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use pauli_riskrt_demo::policy_binding::{OfflinePolicyProposal, consume, inspect, reserve};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_pauli::durable::DurableReviewer;

struct Lab {
    root: PathBuf,
}

impl Lab {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let root = std::env::temp_dir().join(format!(
                "pauli-policy-binding-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&root) {
                Ok(()) => return Self { root },
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        }
    }

    fn lease(&self) -> PortfolioLease {
        PortfolioLease::acquire(&self.root, fixture::PORTFOLIO).unwrap()
    }

    fn create(&self) -> DurableReviewer {
        DurableReviewer::create(self.root.join("riskj"), fixture::PORTFOLIO, 16).unwrap()
    }

    fn recover(&self) -> DurableReviewer {
        DurableReviewer::recover(self.root.join("riskj"), fixture::PORTFOLIO).unwrap()
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn plan() -> OfflinePolicyProposal {
    fixture::proposal("100", 12, "47000").unwrap()
}

#[test]
fn deterministic_identity_binds_policy_even_when_order_is_identical() {
    let p = plan();
    let q = fixture::proposal("100.00", 12, "48000").unwrap();
    assert_eq!(p.plan().limit_usd, q.plan().limit_usd);
    assert_eq!(p.plan().quantity_lots, q.plan().quantity_lots);
    assert_ne!(p.binding_id(), q.binding_id());
    assert_ne!(p.fingerprint(), q.fingerprint());
    assert_eq!(p.binding_id(), plan().binding_id());
    assert_eq!(p.fingerprint(), plan().fingerprint());
    assert_ne!(
        p.fingerprint(),
        fixture::proposal("100", 0, "47000").unwrap().fingerprint()
    );
    assert_ne!(
        p.fingerprint(),
        fixture::proposal("99", 12, "47000").unwrap().fingerprint()
    );
}

#[test]
fn reserve_consume_recover_without_submission_or_release() {
    let lab = Lab::new();
    let p = plan();
    let (policy, snapshot) = fixture::risk();
    let reserved = {
        let lease = lab.lease();
        let mut reviewer = lab.create();
        let receipt = reserve(&p, &mut reviewer, &lease, &policy, &snapshot, fixture::NOW).unwrap();
        assert_eq!(receipt["risk_state"], "Reserved");
        assert_eq!(receipt["reserved_usd_cents"], 9999);
        assert_eq!(receipt["plan"]["limit_usd"], "46861.68");
        assert_eq!(receipt["plan"]["quantity_lots"], 211260);
        let sequence = reviewer.last_sequence();
        assert!(reserve(&p, &mut reviewer, &lease, &policy, &snapshot, fixture::NOW).is_err());
        assert_eq!(reviewer.last_sequence(), sequence);
        receipt
    };
    let consumed = {
        let lease = lab.lease();
        let mut reviewer = lab.recover();
        assert_eq!(inspect(&plan(), &reviewer, &lease).unwrap(), reserved);
        let sequence = reviewer.last_sequence();
        let altered = fixture::proposal("100", 12, "48000").unwrap();
        assert!(
            consume(
                &altered,
                &mut reviewer,
                &lease,
                &policy,
                &snapshot,
                &fixture::fresh(),
                fixture::FRESH_NOW
            )
            .is_err()
        );
        assert_eq!(reviewer.last_sequence(), sequence);
        let receipt = consume(
            &p,
            &mut reviewer,
            &lease,
            &policy,
            &snapshot,
            &fixture::fresh(),
            fixture::FRESH_NOW,
        )
        .unwrap();
        assert_eq!(reviewer.last_sequence(), sequence + 1);
        assert_eq!(receipt["risk_state"], "Consumed");
        assert_eq!(receipt["submission_requests"], 0);
        assert_eq!(receipt["trading_authorized"], false);
        assert_eq!(receipt["ledger_postings"], 0);
        assert_eq!(receipt["reservation_releases"], 0);
        assert_eq!(receipt["hold_retained"], true);
        receipt
    };
    let lease = lab.lease();
    let mut reviewer = lab.recover();
    let sequence = reviewer.last_sequence();
    assert_eq!(inspect(&plan(), &reviewer, &lease).unwrap(), consumed);
    assert!(
        consume(
            &p,
            &mut reviewer,
            &lease,
            &policy,
            &snapshot,
            &fixture::fresh(),
            fixture::FRESH_NOW
        )
        .is_err()
    );
    assert_eq!(reviewer.last_sequence(), sequence);
    assert_eq!(
        reviewer
            .registry()
            .active_reservation()
            .unwrap()
            .reserved_usd_cents(),
        9999
    );
}

#[test]
fn risk_refusals_do_not_reserve() {
    let lab = Lab::new();
    let p = plan();
    let lease = lab.lease();
    let mut reviewer = lab.create();
    let (policy, snapshot) = fixture::risk();
    let initial = reviewer.last_sequence();
    let mut no_cash = snapshot.clone();
    no_cash.available_usd_cents = 9998;
    assert!(reserve(&p, &mut reviewer, &lease, &policy, &no_cash, fixture::NOW).is_err());

    let mut wrong_fee = policy.clone();
    wrong_fee.fee_buffer_bps = 99;
    assert!(
        reserve(
            &p,
            &mut reviewer,
            &lease,
            &wrong_fee,
            &snapshot,
            fixture::NOW
        )
        .is_err()
    );

    let mut wrong_account = snapshot.clone();
    wrong_account.portfolio_id = "other".into();
    assert!(
        reserve(
            &p,
            &mut reviewer,
            &lease,
            &policy,
            &wrong_account,
            fixture::NOW
        )
        .is_err()
    );

    let wrong_lease = PortfolioLease::acquire(&lab.root, "other").unwrap();
    assert!(
        reserve(
            &p,
            &mut reviewer,
            &wrong_lease,
            &policy,
            &snapshot,
            fixture::NOW
        )
        .is_err()
    );
    assert!(
        reserve(
            &p,
            &mut reviewer,
            &lease,
            &policy,
            &snapshot,
            fixture::NOW + 1000
        )
        .is_err()
    );
    assert_eq!(reviewer.last_sequence(), initial);
    assert!(reviewer.registry().active_reservation().is_none());
}

#[test]
fn stale_changed_crossed_expired_and_changed_risk_evidence_refuse_without_consumption() {
    let lab = Lab::new();
    let p = plan();
    let lease = lab.lease();
    let mut reviewer = lab.create();
    let (policy, snapshot) = fixture::risk();
    let original_receipt =
        reserve(&p, &mut reviewer, &lease, &policy, &snapshot, fixture::NOW).unwrap();
    let initial = reviewer.last_sequence();
    let unchanged = fixture::original();
    let mut moved = fixture::fresh();
    moved.book.bid_price = "46918.00".into();
    moved.book.ask_price = "46918.01".into();
    let mut crossed = fixture::fresh();
    crossed.book.bid_price = "46800.00".into();
    crossed.book.ask_price = "46800.01".into();
    let mut product_changed = fixture::fresh();
    product_changed.product.quote_min_size = "2".into();
    for (market, clock) in [
        (unchanged, fixture::FRESH_NOW),
        (moved, fixture::FRESH_NOW),
        (crossed, fixture::FRESH_NOW),
        (product_changed, fixture::FRESH_NOW),
        (fixture::fresh(), fixture::FRESH_NOW + 1000),
        (fixture::fresh(), fixture::NOW + 30_000),
    ] {
        assert!(
            consume(
                &p,
                &mut reviewer,
                &lease,
                &policy,
                &snapshot,
                &market,
                clock
            )
            .is_err()
        );
        assert_eq!(reviewer.last_sequence(), initial);
        assert_eq!(inspect(&p, &reviewer, &lease).unwrap(), original_receipt);
    }
    let mut changed_snapshot = snapshot.clone();
    changed_snapshot.version += 1;
    assert!(
        consume(
            &p,
            &mut reviewer,
            &lease,
            &policy,
            &changed_snapshot,
            &fixture::fresh(),
            fixture::FRESH_NOW
        )
        .is_err()
    );
    assert_eq!(reviewer.last_sequence(), initial);
    assert_eq!(inspect(&p, &reviewer, &lease).unwrap(), original_receipt);
}

#[test]
fn zero_offset_and_larger_budget_are_offline_only() {
    let p = fixture::proposal("1000", 0, "47000").unwrap();
    assert_eq!(p.plan().limit_usd, "46917.99");
    assert!(p.plan().modeled_total_reserve_cents <= 100_000);
    assert!(!p.plan().trading_authorized);
    assert!(fixture::proposal("1000.01", 0, "47000").is_err());
    assert!(fixture::proposal("100", 51, "47000").is_err());
    assert!(fixture::proposal("100", 0, "46000").is_err());
}
