#[path = "../examples/support/ioc_fixture.rs"]
mod fixture;

use pauli_core::{
    journal::JournalWriter,
    lifecycle::OrderEvent,
    replay::{RecordAction, ReplayRecord},
};
use pauli_riskrt_demo::ioc_binding::{
    IOC_FIXTURE_PORTFOLIO, IocProposal, reserve,
    simulation::{FixtureAdmission, FixtureExecution, Scenario, StopAfter},
};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_pauli::durable::DurableReviewer;
use serde_json::Value;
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
                "pauli-ioc-sim-{}-{}",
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
    fn create(&self, p: &IocProposal, lease: &PortfolioLease) -> DurableReviewer {
        let mut r =
            DurableReviewer::create(self.0.join("riskj"), IOC_FIXTURE_PORTFOLIO, 16).unwrap();
        let (policy, snapshot) = fixture::risk();
        reserve(p, &mut r, lease, &policy, &snapshot, fixture::NOW).unwrap();
        r
    }
    fn reopen(&self) -> DurableReviewer {
        DurableReviewer::recover(self.0.join("riskj"), IOC_FIXTURE_PORTFOLIO).unwrap()
    }
}
impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn proposal() -> IocProposal {
    fixture::proposal("50", 2, "47000").unwrap()
}
fn execute(
    e: &FixtureExecution<'_>,
    r: &mut DurableReviewer,
    lease: &PortfolioLease,
    stop: StopAfter,
) -> Result<Value, Box<dyn std::error::Error>> {
    let (policy, snapshot) = fixture::risk();
    e.execute(
        r,
        lease,
        FixtureAdmission {
            policy: &policy,
            risk_snapshot: &snapshot,
            fresh: &fixture::fresh(),
            now_ms: fixture::FRESH_NOW,
        },
        stop,
    )
}

#[test]
fn full_partial_zero_and_repeat_recovery() {
    for (scenario, filled, status, gross, fee, debit) in [
        (
            Scenario::Full,
            105482,
            "FILLED",
            "49.4949918658",
            "0.247474959329",
            "49.742466825129",
        ),
        (
            Scenario::Partial,
            52741,
            "CANCELLED",
            "24.74502238",
            "0.1237251119",
            "24.8687474919",
        ),
        (Scenario::Zero, 0, "CANCELLED", "0", "0", "0"),
    ] {
        let lab = Lab::new();
        let p = proposal();
        let lease = lab.lease();
        let mut r = lab.create(&p, &lease);
        let directory = lab.0.join("exec");
        let e = FixtureExecution {
            directory: &directory,
            proposal: &p,
            scenario,
        };
        let result = execute(&e, &mut r, &lease, StopAfter::Complete).unwrap();
        let s = &result["report"]["settlement"];
        assert_eq!(s["filled_lots"], filled);
        assert_eq!(s["canceled_lots"], 105482 - filled);
        assert_eq!(s["terminal_status"], status);
        assert_eq!(s["gross_usd"], gross);
        assert_eq!(s["commission_usd"], fee);
        assert_eq!(s["debit_usd"], debit);
        assert_eq!(result["report"]["synthetic_attempts"], 1);
        assert_eq!(result["report"]["submission_requests"], 0);
        assert_eq!(result["report"]["ledger_postings"], 0);
        assert_eq!(result["report"]["reservation_releases"], 0);
        assert_eq!(result["trading_authorized"], false);
        assert_eq!(
            r.registry()
                .active_reservation()
                .unwrap()
                .reserved_usd_cents(),
            5000
        );
        let journal = fs::read(directory.join("journal.bin")).unwrap();
        let risk = fs::read(lab.0.join("riskj")).unwrap();
        drop(r);
        let mut r = lab.reopen();
        assert_eq!(e.recover(&r, &lease).unwrap(), result);
        assert!(execute(&e, &mut r, &lease, StopAfter::Complete).is_err());
        assert_eq!(fs::read(directory.join("journal.bin")).unwrap(), journal);
        assert_eq!(fs::read(lab.0.join("riskj")).unwrap(), risk);
    }
}

#[test]
fn missing_report_is_unresolved_forever_without_evidence() {
    let lab = Lab::new();
    let p = proposal();
    let lease = lab.lease();
    let mut r = lab.create(&p, &lease);
    let directory = lab.0.join("exec");
    let e = FixtureExecution {
        directory: &directory,
        proposal: &p,
        scenario: Scenario::Full,
    };
    assert!(execute(&e, &mut r, &lease, StopAfter::Marker).is_err());
    let journal = fs::read(directory.join("journal.bin")).unwrap();
    let risk = fs::read(lab.0.join("riskj")).unwrap();
    drop(r);
    let mut r = lab.reopen();
    assert!(e.recover(&r, &lease).is_err());
    assert!(execute(&e, &mut r, &lease, StopAfter::Complete).is_err());
    assert!(!directory.join("report.json").exists());
    assert!(!directory.join("completion.json").exists());
    assert_eq!(fs::read(directory.join("journal.bin")).unwrap(), journal);
    assert_eq!(fs::read(lab.0.join("riskj")).unwrap(), risk);
}

#[test]
fn retained_report_recovers_and_conflicts_refuse() {
    for conflict in ["none", "report", "journal", "scenario"] {
        let lab = Lab::new();
        let p = proposal();
        let lease = lab.lease();
        let mut r = lab.create(&p, &lease);
        let directory = lab.0.join("exec");
        let e = FixtureExecution {
            directory: &directory,
            proposal: &p,
            scenario: Scenario::Partial,
        };
        assert!(execute(&e, &mut r, &lease, StopAfter::Report).is_err());
        assert!(directory.join("report.json").exists());
        assert!(!directory.join("completion.json").exists());
        drop(r);
        let r = lab.reopen();
        if conflict == "report" {
            let path = directory.join("report.json");
            let mut v: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            v["settlement"]["commission_usd"] = "0".into();
            fs::write(path, serde_json::to_vec(&v).unwrap()).unwrap();
        }
        if conflict == "journal" {
            let (mut writer, records) =
                JournalWriter::open_existing(directory.join("journal.bin"), 8).unwrap();
            let RecordAction::Register(order) = records[0].action() else {
                panic!()
            };
            writer
                .append(&ReplayRecord::new(
                    writer.last_sequence() + 1,
                    RecordAction::Event {
                        client_order_id: order.client_order_id().clone(),
                        event: OrderEvent::Acknowledged,
                    },
                ))
                .unwrap();
        }
        let before = fs::read(directory.join("journal.bin")).unwrap();
        if conflict == "none" {
            let result = e.recover(&r, &lease).unwrap();
            assert_eq!(e.recover(&r, &lease).unwrap(), result);
            assert_eq!(result["report"]["settlement"]["filled_lots"], 52741);
        } else {
            let wrong = FixtureExecution {
                scenario: if conflict == "scenario" {
                    Scenario::Zero
                } else {
                    Scenario::Partial
                },
                ..e
            };
            assert!(wrong.recover(&r, &lease).is_err());
            assert!(!directory.join("completion.json").exists());
            assert_eq!(fs::read(directory.join("journal.bin")).unwrap(), before);
        }
    }
}

#[test]
fn corrupt_completion_is_not_replaced() {
    let lab = Lab::new();
    let p = proposal();
    let lease = lab.lease();
    let mut r = lab.create(&p, &lease);
    let directory = lab.0.join("exec");
    let e = FixtureExecution {
        directory: &directory,
        proposal: &p,
        scenario: Scenario::Zero,
    };
    execute(&e, &mut r, &lease, StopAfter::Complete).unwrap();
    let completion = directory.join("completion.json");
    fs::write(&completion, b"{").unwrap();
    let journal = fs::read(directory.join("journal.bin")).unwrap();
    assert!(e.recover(&r, &lease).is_err());
    assert_eq!(fs::read(&completion).unwrap(), b"{");
    assert_eq!(fs::read(directory.join("journal.bin")).unwrap(), journal);
}
