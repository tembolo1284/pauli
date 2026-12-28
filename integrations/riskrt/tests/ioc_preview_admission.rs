#[path = "../examples/support/ioc_admission_fixture.rs"]
mod fixture;

use pauli_intent::{
    budget::OfflineBudget,
    ioc_preview::{self as preview, Controls, Source},
};
use pauli_riskrt_demo::ioc_binding::{
    self, IOC_FIXTURE_PORTFOLIO, IocProposal, IocProposalInputs,
    admission::{Observation, PreviewAdmission},
    simulation::{Scenario, StopAfter},
};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_pauli::durable::DurableReviewer;
use serde_json::Value;
use sha2::{Digest, Sha256};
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
                "pauli-ioc-review-{}-{}",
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
        PortfolioLease::acquire(&self.0, IOC_FIXTURE_PORTFOLIO).unwrap()
    }
    fn journal(&self) -> PathBuf {
        self.0.join("riskj")
    }
    fn create(&self) -> DurableReviewer {
        DurableReviewer::create(self.journal(), IOC_FIXTURE_PORTFOLIO, 16).unwrap()
    }
    fn auth(&self, controls: &Controls) -> PreviewAdmission {
        let p = self.0.join("diagnostic.json");
        let digest = preview::save(&p, &fixture::capture(controls.clone()).unwrap()).unwrap();
        PreviewAdmission::load(&p, &digest, controls).unwrap()
    }
}
impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn controls() -> Controls {
    fixture::controls("50", 2, "47000")
}

#[test]
fn independent_review_digest_controls_and_provenance() {
    let lab = Lab::new();
    let c = controls();
    let mut capture = fixture::capture(c.clone()).unwrap();
    let path = lab.0.join("preview.json");
    let digest = preview::save(&path, &capture).unwrap();
    assert!(PreviewAdmission::load(&path, &digest, &c).is_ok());
    assert!(PreviewAdmission::load(&path, "incorrect", &c).is_err());
    for other in [
        fixture::controls("51", 2, "47000"),
        fixture::controls("50", 3, "47000"),
        fixture::controls("50", 2, "48000"),
    ] {
        assert!(PreviewAdmission::load(&path, &digest, &other).is_err());
    }
    let other = lab.0.join("view-only.json");
    capture.source = Source::ViewOnlyObservation;
    let hash = preview::save(&other, &capture).unwrap();
    assert!(PreviewAdmission::load(&other, &hash, &c).is_err());
    let mut wrong = c.clone();
    wrong.portfolio_id = "11111111-1111-1111-1111-111111111111".into();
    let other = lab.0.join("wrong-scope.json");
    let hash = preview::save(&other, &fixture::capture(wrong.clone()).unwrap()).unwrap();
    assert!(PreviewAdmission::load(&other, &hash, &wrong).is_err());
    let mut v: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    v["record"]["trading_authorized"] = true.into();
    fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
    assert!(PreviewAdmission::load(&path, &digest, &c).is_err());
}

#[test]
fn reservation_checks_and_separate_identity_domain() {
    let lab = Lab::new();
    let a = lab.auth(&controls());
    let lease = lab.lease();
    let mut r = lab.create();
    let (policy, snapshot) = fixture::risk();
    let mut early = snapshot.clone();
    early.observed_at = 1;
    let mut excess = snapshot.clone();
    excess.available_usd_cents += 1;
    let before = fs::read(lab.journal()).unwrap();
    assert!(a.reserve(&mut r, &lease, &policy, &snapshot, 2199).is_err());
    assert!(a.reserve(&mut r, &lease, &policy, &early, 2200).is_err());
    assert!(a.reserve(&mut r, &lease, &policy, &excess, 2200).is_err());
    assert_eq!(fs::read(lab.journal()).unwrap(), before);
    let result = a.reserve(&mut r, &lease, &policy, &snapshot, 2200).unwrap();
    assert_eq!(result["risk"]["reserved_usd_cents"], 5000);
    assert_eq!(result["risk"]["risk_state"], "Reserved");
    let before = fs::read(lab.journal()).unwrap();
    assert!(a.reserve(&mut r, &lease, &policy, &snapshot, 2200).is_err());
    assert_eq!(fs::read(lab.journal()).unwrap(), before);
    let mut c = fixture::capture(controls()).unwrap();
    let digest = result["diagnostic_sha256"].as_str().unwrap();
    let logical = format!(
        "{:x}",
        Sha256::digest(format!("pauli.fixture-ioc-preview-admission.v1:{digest}"))
    );
    let unbound = IocProposal::build(
        &c.initial_market,
        IocProposalInputs {
            logical_proposal_id: &logical,
            leg_id: "preview-ioc-spot",
            observed_at_ms: 1200,
            valid_until: 7,
            market_policy: preview::POLICY,
            budget: OfflineBudget::from_usd("50").unwrap(),
            slippage_bps: 2,
            hard_ceiling_usd: "47000",
        },
    )
    .unwrap();
    assert_ne!(
        unbound.binding_id(),
        result["risk"]["binding_id"].as_str().unwrap()
    );
    assert!(ioc_binding::inspect(&unbound, &r, &lease).is_err());
    c.response.preview.preview_id = Some("different-clean-preview".into());
    let path = lab.0.join("other.json");
    let hash = preview::save(&path, &c).unwrap();
    let other = PreviewAdmission::load(&path, &hash, &controls()).unwrap();
    assert!(other.inspect(&r, &lease).is_err());
    drop(r);
    let r = DurableReviewer::recover(lab.journal(), IOC_FIXTURE_PORTFOLIO).unwrap();
    assert_eq!(a.inspect(&r, &lease).unwrap(), result);
}

#[test]
fn changed_or_stale_admission_refuses_before_execution_claim() {
    let lab = Lab::new();
    let a = lab.auth(&controls());
    let lease = lab.lease();
    let mut r = lab.create();
    let (policy, snapshot) = fixture::risk();
    a.reserve(&mut r, &lease, &policy, &snapshot, 2200).unwrap();
    let c = fixture::capture(controls()).unwrap();
    let before = fs::read(lab.journal()).unwrap();
    let dir = lab.0.join("exec");
    for fault in [
        "stale-context",
        "cash",
        "trade",
        "scope",
        "product",
        "stale-book",
        "moved-bid",
        "moved-ask",
        "risk-version",
        "policy-version",
        "same-version-risk",
        "same-version-policy",
        "expiry",
    ] {
        let (mut context, mut market) = fixture::fresh(&c);
        let mut risk = snapshot.clone();
        let mut p = policy.clone();
        let mut now = 3200;
        match fault {
            "stale-context" => context.balances_observed_at = 2,
            "cash" => context.balances[0].available = "999.99".into(),
            "trade" => context.binding.can_trade = true,
            "scope" => context.balances[0].portfolio_id = "other".into(),
            "product" => context.product.quote_max_size = "999999".into(),
            "stale-book" => market = c.final_market.clone(),
            "moved-bid" => market.book.bid_price = "46917.98".into(),
            "moved-ask" => market.book.ask_price = "46918.01".into(),
            "risk-version" => risk.version += 1,
            "policy-version" => p.version += 1,
            "same-version-risk" => risk.available_usd_cents -= 1,
            "same-version-policy" => p.max_gross_position_cents += 1,
            "expiry" => now = 7200,
            _ => unreachable!(),
        }
        let result = a.execute(
            &dir,
            Scenario::Full,
            &mut r,
            &lease,
            Observation {
                context: &context,
                market: &market,
                policy: &p,
                risk_snapshot: &risk,
                now_ms: now,
            },
            StopAfter::Complete,
        );
        assert!(result.is_err(), "{fault}");
        assert!(!dir.exists(), "{fault}");
        assert_eq!(fs::read(lab.journal()).unwrap(), before, "{fault}");
    }
}

#[test]
fn all_outcomes_and_exact_retained_admission_recover_without_resubmission() {
    for (scenario, stop, lots) in [
        (Scenario::Full, StopAfter::Complete, 105482),
        (Scenario::Partial, StopAfter::Report, 52741),
        (Scenario::Zero, StopAfter::Complete, 0),
        (Scenario::Full, StopAfter::Marker, 0),
    ] {
        let lab = Lab::new();
        let a = lab.auth(&controls());
        let lease = lab.lease();
        let mut r = lab.create();
        let (policy, snapshot) = fixture::risk();
        a.reserve(&mut r, &lease, &policy, &snapshot, 2200).unwrap();
        let (context, market) = fixture::fresh(&fixture::capture(controls()).unwrap());
        let o = Observation {
            context: &context,
            market: &market,
            policy: &policy,
            risk_snapshot: &snapshot,
            now_ms: fixture::EXECUTE_MS,
        };
        let dir = lab.0.join("exec");
        let result = a.execute(&dir, scenario, &mut r, &lease, o, stop);
        assert_eq!(result.is_ok(), stop == StopAfter::Complete);
        let before = fs::read(lab.journal()).unwrap();
        drop(r);
        let mut r = DurableReviewer::recover(lab.journal(), IOC_FIXTURE_PORTFOLIO).unwrap();
        let another = lab.0.join("second-exec");
        assert!(
            a.execute(&another, scenario, &mut r, &lease, o, StopAfter::Complete)
                .is_err()
        );
        assert!(!another.exists());
        let mut altered = context.clone();
        altered.balances[0].held = "0.01".into();
        assert!(
            a.recover(
                &dir,
                scenario,
                &r,
                &lease,
                Observation {
                    context: &altered,
                    ..o
                }
            )
            .is_err()
        );
        let mut changed = policy.clone();
        changed.max_gross_position_cents += 1;
        assert!(
            a.recover(
                &dir,
                scenario,
                &r,
                &lease,
                Observation {
                    policy: &changed,
                    ..o
                }
            )
            .is_err()
        );
        let recovered = a.recover(&dir, scenario, &r, &lease, o);
        if stop == StopAfter::Marker {
            assert!(recovered.is_err());
            assert!(!dir.join("report.json").exists());
            assert!(!dir.join("completion.json").exists());
        } else {
            let v = recovered.unwrap();
            if let Ok(original) = result {
                assert_eq!(original, v);
            }
            let claim = &v["report"]["claim"];
            assert_eq!(claim["preview_admission"]["controls"]["budget_usd"], "50");
            assert_eq!(
                claim["preview_admission"]["diagnostic_sha256"],
                a.inspect(&r, &lease).unwrap()["diagnostic_sha256"]
            );
            assert_eq!(v["report"]["settlement"]["filled_lots"], lots);
            assert_eq!(v["report"]["submission_requests"], 0);
            assert_eq!(v["report"]["ledger_postings"], 0);
            assert_eq!(v["report"]["reservation_releases"], 0);
            assert_eq!(v["trading_authorized"], false);
            assert_eq!(v["hold_retained"], true);
            let journal = fs::read(dir.join("journal.bin")).unwrap();
            assert_eq!(a.recover(&dir, scenario, &r, &lease, o).unwrap(), v);
            assert_eq!(fs::read(dir.join("journal.bin")).unwrap(), journal);
        }
        assert_eq!(fs::read(lab.journal()).unwrap(), before);
        assert_eq!(
            r.registry()
                .active_reservation()
                .unwrap()
                .reserved_usd_cents(),
            5000
        );
    }
}
