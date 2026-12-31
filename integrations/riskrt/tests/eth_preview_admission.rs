#[path = "../examples/support/eth_admission_fixture.rs"]
mod fixture;
use fixture::f;
use pauli_intent::{
    eth_preview::{self, Controls},
    ioc_preview::Source,
};
use pauli_riskrt_demo::eth_binding::{
    ETH_FIXTURE_PORTFOLIO,
    admission::{Observation, PreviewAdmission, RiskInputs},
    reserve,
    simulation::{Scenario, StopAfter},
};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_crypto::{Policy, Snapshot};
use riskrt_pauli::durable::DurableReviewer;
use serde_json::Value;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

struct Lab {
    root: PathBuf,
    lease: PortfolioLease,
    controls: Controls,
    policy: Policy,
    snapshot: Snapshot,
    digest: String,
}
impl Lab {
    fn new(kind: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "pauli-eth-admission-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let lease = PortfolioLease::acquire(&root, ETH_FIXTURE_PORTFOLIO).unwrap();
        let controls = fixture::controls(kind);
        let digest = eth_preview::save(
            &root.join("preview.json"),
            &fixture::capture(controls.clone()).unwrap(),
        )
        .unwrap();
        let (policy, snapshot) = f::risk();
        Self {
            root,
            lease,
            controls,
            policy,
            snapshot,
            digest,
        }
    }
    fn load(&self) -> PreviewAdmission {
        PreviewAdmission::load(
            &self.root.join("preview.json"),
            &self.digest,
            "eth-review-test",
            &self.controls,
            RiskInputs {
                inventory: &f::inventory(f::NOW),
                policy: &self.policy,
                snapshot: &self.snapshot,
            },
        )
        .unwrap()
    }
    fn reviewer(&self) -> DurableReviewer {
        DurableReviewer::create(self.root.join("risk.bin"), ETH_FIXTURE_PORTFOLIO, 16).unwrap()
    }
    fn recovered(&self) -> DurableReviewer {
        DurableReviewer::recover(self.root.join("risk.bin"), ETH_FIXTURE_PORTFOLIO).unwrap()
    }
    fn risk_bytes(&self) -> Vec<u8> {
        fs::read(self.root.join("risk.bin")).unwrap()
    }
    fn run(
        &self,
        a: &PreviewAdmission,
        r: &mut DurableReviewer,
        scenario: Scenario,
        stop: StopAfter,
    ) -> Result<Value, Box<dyn std::error::Error>> {
        a.execute(
            &self.root.join("order"),
            scenario,
            r,
            &self.lease,
            Observation {
                view: &fixture::view(&self.controls, f::FRESH),
                inventory: &f::inventory(f::FRESH),
                policy: &self.policy,
                snapshot: &self.snapshot,
                now_ms: f::FRESH,
            },
            stop,
        )
    }
    fn recover(
        &self,
        a: &PreviewAdmission,
        r: &DurableReviewer,
        scenario: Scenario,
    ) -> Result<Value, Box<dyn std::error::Error>> {
        a.recover(
            &self.root.join("order"),
            scenario,
            r,
            &self.lease,
            Observation {
                view: &fixture::view(&self.controls, f::FRESH),
                inventory: &f::inventory(f::FRESH),
                policy: &self.policy,
                snapshot: &self.snapshot,
                now_ms: f::FRESH,
            },
        )
    }
}
impl Drop for Lab {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

#[test]
fn four_policies_three_outcomes_recover_identically() {
    for (kind, lots, cash) in [
        ("passive-buy", 7076, 5000),
        ("ioc-buy", 3534, 2500),
        ("passive-sell", 2000, 0),
        ("ioc-sell", 2000, 0),
    ] {
        for (scenario, filled) in [
            (Scenario::Full, lots),
            (Scenario::Partial, lots / 2),
            (Scenario::Zero, 0),
        ] {
            let lab = Lab::new(kind);
            let a = lab.load();
            let mut r = lab.reviewer();
            let reserved = a.reserve(&mut r, &lab.lease, f::NOW).unwrap();
            assert_eq!(reserved["diagnostic_sha256"], lab.digest);
            assert_eq!(reserved["risk"]["risk_state"], "Reserved");
            assert!(lab.run(&a, &mut r, scenario, StopAfter::Report).is_err());
            drop(r);
            let r = lab.recovered();
            let before = lab.risk_bytes();
            let a = lab.load();
            let receipt = lab.recover(&a, &r, scenario).unwrap();
            assert_eq!(receipt, lab.recover(&a, &r, scenario).unwrap());
            let report = &receipt["report"];
            let review = &report["claim"]["preview_admission"];
            assert_eq!(review["diagnostic_sha256"], lab.digest);
            assert_eq!(review["risk_inputs_sha256"], reserved["risk_inputs_sha256"]);
            assert_eq!(report["settlement"]["filled_lots"], filled);
            assert_eq!(report["settlement"]["canceled_lots"], lots - filled);
            assert_eq!(receipt["actual_reserved_usd_cents"], cash);
            assert_eq!(receipt["hold_retained"], true);
            assert_eq!(report["submission_requests"], 0);
            assert_eq!(report["ledger_postings"], 0);
            assert_eq!(report["reservation_releases"], 0);
            assert_eq!(receipt["trading_authorized"], false);
            assert_eq!(before, lab.risk_bytes());
        }
    }
}

#[test]
fn wrong_digest_controls_source_and_funding_rejected_before_reservation() {
    let lab = Lab::new("ioc-buy");
    let path = lab.root.join("preview.json");
    let inventory = f::inventory(f::NOW);
    let risk = RiskInputs {
        inventory: &inventory,
        policy: &lab.policy,
        snapshot: &lab.snapshot,
    };
    let load = |path: &std::path::Path, digest: &str, controls: &Controls, risk| {
        PreviewAdmission::load(path, digest, "eth-review-test", controls, risk)
    };
    assert!(load(&path, &"0".repeat(64), &lab.controls, risk).is_err());
    let mut other = lab.controls.clone();
    other.distance_bps += 1;
    assert!(load(&path, &lab.digest, &other, risk).is_err());
    let mut snapshot = lab.snapshot.clone();
    snapshot.available_usd_cents -= 1;
    assert!(
        load(
            &path,
            &lab.digest,
            &lab.controls,
            RiskInputs {
                snapshot: &snapshot,
                ..risk
            }
        )
        .is_err()
    );
    let mut capture = fixture::capture(lab.controls.clone()).unwrap();
    capture.source = Source::ViewOnlyObservation;
    let other_path = lab.root.join("view.json");
    let other_digest = eth_preview::save(&other_path, &capture).unwrap();
    assert!(load(&other_path, &other_digest, &lab.controls, risk).is_err());
    let wrong_path = lab.root.join("wrong-portfolio.json");
    other = lab.controls.clone();
    other.portfolio_id = "11111111-1111-1111-1111-111111111111".into();
    let wrong_digest =
        eth_preview::save(&wrong_path, &fixture::capture(other.clone()).unwrap()).unwrap();
    assert!(load(&wrong_path, &wrong_digest, &other, risk).is_err());
    assert!(!lab.root.join("risk.bin").exists());
}

#[test]
fn changed_or_stale_observations_do_not_claim_or_consume() {
    let lab = Lab::new("passive-sell");
    let a = lab.load();
    let mut r = lab.reviewer();
    a.reserve(&mut r, &lab.lease, f::NOW).unwrap();
    let before = lab.risk_bytes();
    for case in 0..10 {
        let mut view = fixture::view(&lab.controls, f::FRESH);
        let mut inv = f::inventory(f::FRESH);
        let mut policy = lab.policy.clone();
        let mut snapshot = lab.snapshot.clone();
        let mut now = f::FRESH;
        match case {
            0 => view.account_id = "other-funding".into(),
            1 => view.market.book.bid_size = "0.999999".into(),
            2 => view.context.balances[0].available = "0.009".into(),
            3 => view.context.binding.can_trade = true,
            4 => inv.settled_base = "0.020002".into(),
            5 => inv.available_base = "0.009999".into(),
            6 => policy.max_gross_position_cents += 1,
            7 => snapshot.available_usd_cents += 1,
            8 => view = fixture::view(&lab.controls, f::NOW),
            9 => now = f::NOW + 10_000,
            _ => unreachable!(),
        }
        assert!(
            a.execute(
                &lab.root.join("order"),
                Scenario::Full,
                &mut r,
                &lab.lease,
                Observation {
                    view: &view,
                    inventory: &inv,
                    policy: &policy,
                    snapshot: &snapshot,
                    now_ms: now,
                },
                StopAfter::Complete
            )
            .is_err(),
            "case {case}"
        );
        assert!(!lab.root.join("order").exists());
        assert_eq!(lab.risk_bytes(), before);
    }
}

#[test]
fn replacement_diagnostic_same_logical_id_cannot_reissue_or_consume() {
    let lab = Lab::new("ioc-buy");
    let a = lab.load();
    let mut r = lab.reviewer();
    a.reserve(&mut r, &lab.lease, f::NOW).unwrap();
    let before = lab.risk_bytes();
    let mut capture = fixture::capture(lab.controls.clone()).unwrap();
    capture.response.preview_id = Some("another-fictional-response".into());
    let path = lab.root.join("alternate.json");
    let digest = eth_preview::save(&path, &capture).unwrap();
    let b = PreviewAdmission::load(
        &path,
        &digest,
        "eth-review-test",
        &lab.controls,
        RiskInputs {
            inventory: &f::inventory(f::NOW),
            policy: &lab.policy,
            snapshot: &lab.snapshot,
        },
    )
    .unwrap();
    assert!(b.reserve(&mut r, &lab.lease, f::NOW).is_err());
    assert!(
        lab.run(&b, &mut r, Scenario::Full, StopAfter::Complete)
            .is_err()
    );
    let plain = f::propose(
        "eth-review-test",
        &f::market(f::NOW),
        &f::inventory(f::NOW),
        f::controls("ioc-buy").unwrap(),
    )
    .unwrap();
    assert!(
        reserve(
            &plain,
            &mut r,
            &lab.lease,
            &lab.policy,
            &lab.snapshot,
            f::NOW
        )
        .is_err()
    );
    assert_eq!(before, lab.risk_bytes());
    assert!(!lab.root.join("order").exists());
    fs::copy(&path, lab.root.join("preview.json")).unwrap();
    assert!(
        lab.run(&a, &mut r, Scenario::Full, StopAfter::Complete)
            .is_err()
    );
    assert_eq!(before, lab.risk_bytes());
}

#[test]
fn completed_attempt_not_reissued_and_altered_retained_review_rejected() {
    let lab = Lab::new("ioc-sell");
    let a = lab.load();
    let mut r = lab.reviewer();
    a.reserve(&mut r, &lab.lease, f::NOW).unwrap();
    let receipt = lab
        .run(&a, &mut r, Scenario::Partial, StopAfter::Complete)
        .unwrap();
    let before = lab.risk_bytes();
    assert!(
        lab.run(&a, &mut r, Scenario::Partial, StopAfter::Complete)
            .is_err()
    );
    assert!(lab.recover(&a, &r, Scenario::Full).is_err());
    assert_eq!(receipt, lab.recover(&a, &r, Scenario::Partial).unwrap());
    let path = lab.root.join("order/claim.json");
    let mut claim: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    claim["preview_admission"]["diagnostic_sha256"] = Value::String("0".repeat(64));
    fs::write(&path, serde_json::to_vec_pretty(&claim).unwrap()).unwrap();
    assert!(lab.recover(&a, &r, Scenario::Partial).is_err());
    assert_eq!(before, lab.risk_bytes());
}

#[test]
fn ambiguous_boundaries_never_regenerate_a_report() {
    for stop in [StopAfter::Claimed, StopAfter::Consumed, StopAfter::Marker] {
        let lab = Lab::new("passive-buy");
        let a = lab.load();
        let mut r = lab.reviewer();
        a.reserve(&mut r, &lab.lease, f::NOW).unwrap();
        assert!(lab.run(&a, &mut r, Scenario::Full, stop).is_err());
        drop(r);
        let mut r = lab.recovered();
        let before = lab.risk_bytes();
        assert!(lab.recover(&a, &r, Scenario::Full).is_err());
        assert!(
            lab.run(&a, &mut r, Scenario::Full, StopAfter::Complete)
                .is_err()
        );
        assert!(!lab.root.join("order/report.json").exists());
        assert!(!lab.root.join("order/completion.json").exists());
        assert_eq!(before, lab.risk_bytes());
    }
}
