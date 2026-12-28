#[path = "../examples/support/sell_admission_fixture.rs"]
mod fixture;

use pauli_intent::{
    ioc_preview::Source,
    market::sell::InventoryObservation,
    sell_preview::{self as preview, Capture, Controls, Kind},
};
use pauli_riskrt_demo::sell_binding::{
    SELL_FIXTURE_PORTFOLIO,
    admission::{Observation, PreviewAdmission, RiskInputs},
    simulation::{Scenario, StopAfter},
};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_crypto::{Policy, Snapshot};
use riskrt_pauli::durable::DurableReviewer;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

struct Lab(PathBuf);
impl Lab {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let p = std::env::temp_dir().join(format!(
                "pauli-sell-admission-{}-{}",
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
    fn reviewer(&self) -> DurableReviewer {
        DurableReviewer::create(self.0.join("riskj"), SELL_FIXTURE_PORTFOLIO, 16).unwrap()
    }
    fn reopen(&self) -> DurableReviewer {
        DurableReviewer::recover(self.0.join("riskj"), SELL_FIXTURE_PORTFOLIO).unwrap()
    }
}
impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Case {
    lab: Lab,
    controls: Controls,
    capture: Capture,
    path: PathBuf,
    digest: String,
    policy: Policy,
    snapshot: Snapshot,
    initial: InventoryObservation,
    fresh: InventoryObservation,
    view: preview::Observation,
}
impl Case {
    fn new(kind: Kind) -> Self {
        let lab = Lab::new();
        let controls = fixture::controls(kind, "0.001", 2, "46000");
        let capture = fixture::capture(controls.clone()).unwrap();
        let path = lab.0.join("diagnostic.json");
        let digest = preview::save(&path, &capture).unwrap();
        let (policy, snapshot) = fixture::risk();
        let view = fixture::fresh(&capture);
        Self {
            lab,
            controls,
            capture,
            path,
            digest,
            policy,
            snapshot,
            initial: fixture::inventory(fixture::RESERVE_MS),
            fresh: fixture::inventory(fixture::EXECUTE_MS),
            view,
        }
    }
    fn inputs(&self) -> RiskInputs<'_> {
        RiskInputs {
            inventory: &self.initial,
            policy: &self.policy,
            snapshot: &self.snapshot,
        }
    }
    fn load(&self) -> PreviewAdmission {
        PreviewAdmission::load(&self.path, &self.digest, &self.controls, self.inputs()).unwrap()
    }
    fn observation(&self) -> Observation<'_> {
        Observation {
            view: &self.view,
            inventory: &self.fresh,
            policy: &self.policy,
            risk_snapshot: &self.snapshot,
            now_ms: fixture::EXECUTE_MS,
        }
    }
    fn reserve(
        &self,
        a: &PreviewAdmission,
        r: &mut DurableReviewer,
        lease: &PortfolioLease,
    ) -> Value {
        a.reserve(r, lease, fixture::RESERVE_MS).unwrap()
    }
}

fn bytes(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap()
}

#[test]
fn both_policies_all_outcomes_and_exact_restart_receipt() {
    for kind in [Kind::Passive, Kind::Ioc] {
        for (scenario, lots) in [
            (Scenario::Full, 100000),
            (Scenario::Partial, 50000),
            (Scenario::Zero, 0),
        ] {
            let c = Case::new(kind);
            let a = c.load();
            let lease = c.lab.lease();
            let mut r = c.lab.reviewer();
            let reserved = c.reserve(&a, &mut r, &lease);
            assert_eq!(reserved["diagnostic_sha256"], c.digest);
            assert_eq!(reserved["risk"]["reserved_sell_lots"], 100000);
            assert_eq!(reserved["risk"]["plan"]["settled_base"], "0.002000009");
            assert_eq!(reserved["risk"]["plan"]["available_base"], "0.001500009");
            let root = c.lab.0.join("execution");
            let result = a
                .execute(
                    &root,
                    scenario,
                    &mut r,
                    &lease,
                    c.observation(),
                    StopAfter::Complete,
                )
                .unwrap();
            let report = &result["report"];
            let admission = &report["claim"]["preview_admission"];
            assert_eq!(admission["diagnostic_sha256"], c.digest);
            assert_eq!(
                admission["risk_inputs_sha256"],
                reserved["risk_inputs_sha256"]
            );
            assert_eq!(report["settlement"]["filled_lots"], lots);
            assert_eq!(report["settlement"]["canceled_lots"], 100000 - lots);
            assert_eq!(result["actual_reserved_sell_lots"], 100000);
            assert_eq!(result["hold_retained"], true);
            assert_eq!(report["synthetic_attempts"], 1);
            assert_eq!(report["submission_requests"], 0);
            assert_eq!(report["ledger_postings"], 0);
            assert_eq!(report["reservation_releases"], 0);
            assert_eq!(admission["authenticated_provenance_verified"], false);
            let risk = bytes(&c.lab.0.join("riskj"));
            let journal = bytes(&root.join("journal.bin"));
            let receipt = bytes(&root.join("completion.json"));
            drop(r);
            let mut r = c.lab.reopen();
            let a = c.load();
            assert_eq!(
                a.recover(&root, scenario, &r, &lease, c.observation())
                    .unwrap(),
                result
            );
            assert!(
                a.execute(
                    &root,
                    scenario,
                    &mut r,
                    &lease,
                    c.observation(),
                    StopAfter::Complete
                )
                .is_err()
            );
            assert_eq!(bytes(&c.lab.0.join("riskj")), risk);
            assert_eq!(bytes(&root.join("journal.bin")), journal);
            assert_eq!(bytes(&root.join("completion.json")), receipt);
        }
    }
}

#[test]
fn wrong_digest_controls_source_and_inventory_refused() {
    let mut c = Case::new(Kind::Ioc);
    assert!(PreviewAdmission::load(&c.path, "wrong", &c.controls, c.inputs()).is_err());
    let mut changed = c.controls.clone();
    changed.base_size = "0.0005".into();
    assert!(PreviewAdmission::load(&c.path, &c.digest, &changed, c.inputs()).is_err());
    let mut inventory = c.initial.clone();
    inventory.available_base = "0.001500008".into(); // same whole lots, changed dust
    assert!(
        PreviewAdmission::load(
            &c.path,
            &c.digest,
            &c.controls,
            RiskInputs {
                inventory: &inventory,
                ..c.inputs()
            }
        )
        .is_err()
    );
    let mut snapshot = c.snapshot.clone();
    snapshot
        .assets
        .get_mut(&riskrt_crypto::Asset::Btc)
        .unwrap()
        .position_lots -= 1;
    assert!(
        PreviewAdmission::load(
            &c.path,
            &c.digest,
            &c.controls,
            RiskInputs {
                snapshot: &snapshot,
                ..c.inputs()
            }
        )
        .is_err()
    );
    c.capture.source = Source::ViewOnlyObservation;
    let path = c.lab.0.join("view.json");
    let digest = preview::save(&path, &c.capture).unwrap();
    assert!(PreviewAdmission::load(&path, &digest, &c.controls, c.inputs()).is_err());
}

#[test]
fn changed_risk_or_fresh_observations_refused_before_attempt() {
    let c = Case::new(Kind::Passive);
    let a = c.load();
    let lease = c.lab.lease();
    let mut r = c.lab.reviewer();
    c.reserve(&a, &mut r, &lease);
    let root = c.lab.0.join("execution");
    let risk = bytes(&c.lab.0.join("riskj"));
    for conflict in [
        "old", "account", "balance", "book", "dust", "held", "policy", "snapshot", "expired",
    ] {
        let mut view = c.view.clone();
        let mut inventory = c.fresh.clone();
        let mut policy = c.policy.clone();
        let mut snapshot = c.snapshot.clone();
        let mut now = fixture::EXECUTE_MS;
        match conflict {
            "old" => view = c.capture.final_observation.clone(),
            "account" => view.account_id = "other-account".into(),
            "balance" => view.context.balances[0].available = "0.001500008".into(),
            "book" => view.market.book.bid_price = "46917.98".into(),
            "dust" => inventory.settled_base = "0.002000008".into(),
            "held" => view.context.balances[0].held = "0.00000001".into(),
            "policy" => policy.max_gross_position_cents += 1,
            "snapshot" => snapshot.available_usd_cents += 1,
            "expired" => now = 8000,
            _ => unreachable!(),
        }
        let observation = Observation {
            view: &view,
            inventory: &inventory,
            policy: &policy,
            risk_snapshot: &snapshot,
            now_ms: now,
        };
        assert!(
            a.execute(
                &root,
                Scenario::Full,
                &mut r,
                &lease,
                observation,
                StopAfter::Complete
            )
            .is_err(),
            "{conflict}"
        );
        assert!(!root.exists());
        assert_eq!(bytes(&c.lab.0.join("riskj")), risk);
    }
}

#[test]
fn ambiguous_bound_attempts_never_repeat_or_complete() {
    for stop in [StopAfter::Consumed, StopAfter::Marker] {
        let c = Case::new(Kind::Ioc);
        let a = c.load();
        let lease = c.lab.lease();
        let mut r = c.lab.reviewer();
        c.reserve(&a, &mut r, &lease);
        let root = c.lab.0.join("execution");
        assert!(
            a.execute(&root, Scenario::Full, &mut r, &lease, c.observation(), stop)
                .is_err()
        );
        let risk = bytes(&c.lab.0.join("riskj"));
        let journal = bytes(&root.join("journal.bin"));
        drop(r);
        let mut r = c.lab.reopen();
        let a = c.load();
        assert!(
            a.recover(&root, Scenario::Full, &r, &lease, c.observation())
                .is_err()
        );
        assert!(
            a.execute(
                &root,
                Scenario::Full,
                &mut r,
                &lease,
                c.observation(),
                StopAfter::Complete
            )
            .is_err()
        );
        assert!(!root.join("report.json").exists());
        assert!(!root.join("completion.json").exists());
        assert_eq!(bytes(&c.lab.0.join("riskj")), risk);
        assert_eq!(bytes(&root.join("journal.bin")), journal);
    }
}

#[test]
fn retained_preview_and_risk_identity_cannot_be_substituted_on_recovery() {
    let c = Case::new(Kind::Passive);
    let a = c.load();
    let lease = c.lab.lease();
    let mut r = c.lab.reviewer();
    c.reserve(&a, &mut r, &lease);
    let root = c.lab.0.join("execution");
    assert!(
        a.execute(
            &root,
            Scenario::Partial,
            &mut r,
            &lease,
            c.observation(),
            StopAfter::Report
        )
        .is_err()
    );
    drop(r);
    let r = c.lab.reopen();
    let risk = bytes(&c.lab.0.join("riskj"));
    let journal = bytes(&root.join("journal.bin"));
    let mut policy = c.policy.clone();
    policy.max_gross_position_cents += 1;
    let wrong = PreviewAdmission::load(
        &c.path,
        &c.digest,
        &c.controls,
        RiskInputs {
            policy: &policy,
            ..c.inputs()
        },
    )
    .unwrap();
    assert!(wrong.inspect(&r, &lease).is_err());
    assert!(
        wrong
            .recover(
                &root,
                Scenario::Partial,
                &r,
                &lease,
                Observation {
                    policy: &policy,
                    ..c.observation()
                }
            )
            .is_err()
    );
    assert!(
        a.recover(&root, Scenario::Zero, &r, &lease, c.observation())
            .is_err()
    );
    assert!(
        a.recover(
            &root,
            Scenario::Partial,
            &r,
            &lease,
            Observation {
                now_ms: fixture::EXECUTE_MS + 1,
                ..c.observation()
            }
        )
        .is_err()
    );
    let diagnostic = bytes(&c.path);
    fs::remove_file(&c.path).unwrap();
    assert!(
        a.recover(&root, Scenario::Partial, &r, &lease, c.observation())
            .is_err()
    );
    fs::write(&c.path, &diagnostic).unwrap();
    let path = root.join("report.json");
    let original = bytes(&path);
    let mut report: Value = serde_json::from_slice(&original).unwrap();
    report["claim"]["preview_admission"]["diagnostic_sha256"] = "changed".into();
    fs::write(&path, serde_json::to_vec(&report).unwrap()).unwrap();
    assert!(
        a.recover(&root, Scenario::Partial, &r, &lease, c.observation())
            .is_err()
    );
    assert!(!root.join("completion.json").exists());
    assert_eq!(bytes(&root.join("journal.bin")), journal);
    assert_eq!(bytes(&c.lab.0.join("riskj")), risk);
    fs::write(&path, original).unwrap();
    let result = a
        .recover(&root, Scenario::Partial, &r, &lease, c.observation())
        .unwrap();
    assert_eq!(
        result["report"]["settlement"]["terminal_status"],
        "CANCELLED"
    );
    assert_eq!(result["actual_reserved_sell_lots"], 100000);
}

#[test]
fn changed_diagnostic_after_load_blocks_reservation() {
    let c = Case::new(Kind::Ioc);
    let a = c.load();
    let lease = c.lab.lease();
    let mut r = c.lab.reviewer();
    let risk = bytes(&c.lab.0.join("riskj"));
    fs::write(&c.path, b"{}").unwrap();
    assert!(a.reserve(&mut r, &lease, fixture::RESERVE_MS).is_err());
    assert_eq!(bytes(&c.lab.0.join("riskj")), risk);
}
