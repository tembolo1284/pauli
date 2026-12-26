#[path = "../examples/support/ioc_fixture.rs"]
mod fixture;

use pauli_riskrt_demo::ioc_binding::{
    IOC_FIXTURE_PORTFOLIO, IocProposal, consume, inspect, reserve,
};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_pauli::durable::DurableReviewer;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

struct Lab(PathBuf);
impl Lab {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let path = std::env::temp_dir().join(format!(
                "pauli-ioc-binding-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        }
    }
    fn lease(&self) -> PortfolioLease {
        PortfolioLease::acquire(&self.0, IOC_FIXTURE_PORTFOLIO).unwrap()
    }
    fn create(&self) -> DurableReviewer {
        DurableReviewer::create(self.0.join("riskj"), IOC_FIXTURE_PORTFOLIO, 16).unwrap()
    }
    fn recover(&self) -> DurableReviewer {
        DurableReviewer::recover(self.0.join("riskj"), IOC_FIXTURE_PORTFOLIO).unwrap()
    }
}
impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn plan() -> IocProposal {
    fixture::proposal("100", 12, "47000").unwrap()
}

#[test]
fn immutable_identity_and_recovery_receipt() {
    let lab = Lab::new();
    let p = plan();
    let (policy, snapshot) = fixture::risk();
    let lease = lab.lease();
    let mut reviewer = lab.create();
    let reserved = reserve(&p, &mut reviewer, &lease, &policy, &snapshot, fixture::NOW).unwrap();
    assert_eq!(reserved["risk_state"], "Reserved");
    assert_eq!(reserved["reserved_usd_cents"], 9999);
    assert_eq!(reserved["plan"]["limit_usd"], "46974.30");
    assert_eq!(reserved["plan"]["quantity_lots"], 210753);
    let base = reviewer.last_sequence();
    assert!(reserve(&p, &mut reviewer, &lease, &policy, &snapshot, fixture::NOW).is_err());
    let altered = fixture::proposal("100", 12, "48000").unwrap();
    assert_eq!(p.plan().limit_ticks, altered.plan().limit_ticks);
    assert_ne!(p.fingerprint(), altered.fingerprint());
    assert_eq!(plan().fingerprint(), p.fingerprint());
    assert!(inspect(&altered, &reviewer, &lease).is_err());
    assert_eq!(reviewer.last_sequence(), base);
    drop(reviewer);
    let mut reviewer = lab.recover();
    assert_eq!(inspect(&plan(), &reviewer, &lease).unwrap(), reserved);
    for altered in [
        altered,
        fixture::proposal("99", 12, "47000").unwrap(),
        fixture::proposal("100", 11, "47000").unwrap(),
    ] {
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
    }
    assert_eq!(reviewer.last_sequence(), base);
    let consumed = consume(
        &p,
        &mut reviewer,
        &lease,
        &policy,
        &snapshot,
        &fixture::fresh(),
        fixture::FRESH_NOW,
    )
    .unwrap();
    assert_eq!(reviewer.last_sequence(), base + 1);
    assert_eq!(consumed["risk_state"], "Consumed");
    for key in [
        "submission_requests",
        "ledger_postings",
        "reservation_releases",
    ] {
        assert_eq!(consumed[key], 0);
    }
    assert_eq!(consumed["trading_authorized"], false);
    assert_eq!(consumed["hold_retained"], true);
    drop(reviewer);
    let mut reviewer = lab.recover();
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
    assert_eq!(reviewer.last_sequence(), base + 1);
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
fn risk_policy_controls_and_market_refusals_leave_journal_unchanged() {
    let lab = Lab::new();
    let p = plan();
    let (policy, snapshot) = fixture::risk();
    let lease = lab.lease();
    let mut reviewer = lab.create();
    let before = fs::read(lab.0.join("riskj")).unwrap();
    let mut short = snapshot.clone();
    short.available_usd_cents = 9998;
    assert!(reserve(&p, &mut reviewer, &lease, &policy, &short, fixture::NOW).is_err());
    let mut disabled = policy.clone();
    disabled.enabled = false;
    assert!(
        reserve(
            &p,
            &mut reviewer,
            &lease,
            &disabled,
            &snapshot,
            fixture::NOW
        )
        .is_err()
    );
    let mut fee = policy.clone();
    fee.fee_buffer_bps = 99;
    assert!(reserve(&p, &mut reviewer, &lease, &fee, &snapshot, fixture::NOW).is_err());
    let wrong_lease =
        PortfolioLease::acquire(&lab.0, "11111111-1111-1111-1111-111111111111").unwrap();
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
    assert_eq!(fs::read(lab.0.join("riskj")).unwrap(), before);
    let original = reserve(&p, &mut reviewer, &lease, &policy, &snapshot, fixture::NOW).unwrap();
    let before = fs::read(lab.0.join("riskj")).unwrap();

    let mut moved = fixture::fresh();
    moved.book.ask_price = "46918.01".into();
    let mut changed_product = fixture::fresh();
    changed_product.product.quote_min_size = "2".into();
    for (market, clock) in [
        (fixture::original(), fixture::FRESH_NOW),
        (moved, fixture::FRESH_NOW),
        (changed_product, fixture::FRESH_NOW),
        (fixture::fresh(), fixture::FRESH_NOW + 1000),
        (fixture::fresh(), fixture::NOW + 10_000),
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
    }
    let mut changed = snapshot.clone();
    changed.version += 1;
    assert!(
        consume(
            &p,
            &mut reviewer,
            &lease,
            &policy,
            &changed,
            &fixture::fresh(),
            fixture::FRESH_NOW
        )
        .is_err()
    );
    assert_eq!(fs::read(lab.0.join("riskj")).unwrap(), before);
    assert_eq!(inspect(&p, &reviewer, &lease).unwrap(), original);
}

#[test]
fn a_ceiling_must_not_hide_a_moved_ask() {
    let lab = Lab::new();
    let p = fixture::proposal("25", 2, "46919").unwrap();
    let (policy, snapshot) = fixture::risk();
    let lease = lab.lease();
    let mut reviewer = lab.create();
    reserve(&p, &mut reviewer, &lease, &policy, &snapshot, fixture::NOW).unwrap();
    let before = reviewer.last_sequence();
    let mut newer = fixture::fresh();
    newer.book.bid_price = "46918.00".into();
    newer.book.ask_price = "46918.01".into();
    assert!(
        consume(
            &p,
            &mut reviewer,
            &lease,
            &policy,
            &snapshot,
            &newer,
            fixture::FRESH_NOW
        )
        .is_err()
    );
    assert_eq!(reviewer.last_sequence(), before);
}
