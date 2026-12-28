#[path = "../examples/support/sell_fixture.rs"]
mod fixture;

use pauli_core::{
    journal::JournalWriter,
    lifecycle::OrderEvent,
    replay::{RecordAction, ReplayRecord},
};
use pauli_intent::{decimal::ExactDecimal as D, market::sell::SellPolicy};
use pauli_riskrt_demo::sell_binding::{
    FreshSellEvidence, SELL_FIXTURE_PORTFOLIO, SellProposal, reserve,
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
                "pauli-sell-sim-{}-{}",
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
    fn create(&self, p: &SellProposal, lease: &PortfolioLease) -> DurableReviewer {
        let mut r =
            DurableReviewer::create(self.0.join("riskj"), SELL_FIXTURE_PORTFOLIO, 16).unwrap();
        let (policy, snapshot) = fixture::risk();
        reserve(p, &mut r, lease, &policy, &snapshot, fixture::NOW).unwrap();
        r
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
fn proposal() -> SellProposal {
    fixture::propose(
        "sell-simulation",
        SellPolicy::Ioc { slippage_bps: 2 },
        "0.001",
        "46000",
    )
    .unwrap()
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
            fresh: FreshSellEvidence {
                market: &fixture::market(fixture::FRESH_NOW),
                inventory: &fixture::inventory(fixture::FRESH_NOW),
                now_ms: fixture::FRESH_NOW,
            },
        },
        stop,
    )
}

#[test]
fn full_partial_zero_and_repeat_recovery() {
    for (kind, gross_full, gross_partial) in [
        (SellPolicy::Ioc { slippage_bps: 2 }, "46.9133", "23.458995"),
        (
            SellPolicy::Passive { offset_bps: 5 },
            "46.94146",
            "23.47073",
        ),
    ] {
        for (scenario, filled, status, gross) in [
            (Scenario::Full, 100000, "FILLED", gross_full),
            (Scenario::Partial, 50000, "CANCELLED", gross_partial),
            (Scenario::Zero, 0, "CANCELLED", "0"),
        ] {
            let lab = Lab::new();
            let p = fixture::propose("sell-simulation", kind, "0.001", "46000").unwrap();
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
            assert_eq!(s["canceled_lots"], 100000 - filled);
            assert_eq!(s["terminal_status"], status);
            assert_eq!(s["gross_usd"], gross);
            let gross = D::parse(gross).unwrap();
            let fee = gross.checked_mul(D::parse("0.005").unwrap()).unwrap();
            let net = gross.checked_sub(fee).unwrap();
            assert_eq!(s["commission_usd"], fee.to_string());
            assert_eq!(s["net_usd"], net.to_string());
            assert_eq!(s["modeled_cash_credit_usd"], net.to_string());
            let inv = &s["modeled_inventory"];
            let sold = D::parse(match scenario {
                Scenario::Full => "0.001",
                Scenario::Partial => "0.0005",
                Scenario::Zero => "0",
            })
            .unwrap();
            let free = D::parse("0.001500009").unwrap();
            let settled = D::parse("0.002000009").unwrap();
            assert_eq!(inv["free_base_while_remaining_held"], "0.000500009");
            assert_eq!(
                inv["final_available_base"],
                free.checked_sub(sold).unwrap().to_string()
            );
            assert_eq!(
                inv["final_settled_base"],
                settled.checked_sub(sold).unwrap().to_string()
            );
            assert_eq!(inv["terminal_hold_base"], "0");
            assert_eq!(result["actual_reserved_sell_lots"], 100000);
            assert_eq!(result["report"]["synthetic_attempts"], 1);
            assert_eq!(result["report"]["submission_requests"], 0);
            assert_eq!(result["report"]["ledger_postings"], 0);
            assert_eq!(result["report"]["reservation_releases"], 0);
            assert_eq!(result["trading_authorized"], false);
            assert_eq!(
                r.registry()
                    .active_reservation()
                    .unwrap()
                    .reserved_sell_lots(),
                100000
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
    for conflict in [
        "none",
        "report",
        "journal",
        "scenario",
        "claim",
        "truncated",
    ] {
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
        if conflict == "claim" {
            let path = directory.join("claim.json");
            let mut v: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            v["approval_id"] = "wrong".into();
            fs::write(path, serde_json::to_vec(&v).unwrap()).unwrap();
        }
        if conflict == "truncated" {
            let path = directory.join("journal.bin");
            let mut bytes = fs::read(&path).unwrap();
            bytes.pop();
            fs::write(path, bytes).unwrap();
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
            assert_eq!(result["report"]["settlement"]["filled_lots"], 50000);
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

#[test]
fn consumed_without_marker_cannot_recover_or_repeat() {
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
    assert!(execute(&e, &mut r, &lease, StopAfter::Consumed).is_err());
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
fn decimal_difference_is_exact_and_refuses_deficit() {
    let d = |s| D::parse(s).unwrap();
    assert_eq!(
        d("0.001500009").checked_sub(d("0.0015")).unwrap(),
        d("0.000000009")
    );
    assert_eq!(d("1.200").checked_sub(d("1.2")).unwrap(), d("0"));
    assert!(d("0.1").checked_sub(d("0.100000001")).is_err());
}

#[test]
fn passive_cancel_pending_is_not_terminal_until_retained_confirmation_replayed() {
    use pauli_core::lifecycle::OrderStatus;
    use pauli_core::replay::replay;
    use std::num::NonZeroUsize;
    for scenario in [Scenario::Partial, Scenario::Zero] {
        let lab = Lab::new();
        let p = fixture::propose(
            "passive-cancel",
            SellPolicy::Passive { offset_bps: 2 },
            "0.001",
            "46000",
        )
        .unwrap();
        let lease = lab.lease();
        let mut r = lab.create(&p, &lease);
        let directory = lab.0.join("exec");
        let e = FixtureExecution {
            directory: &directory,
            proposal: &p,
            scenario,
        };
        assert!(execute(&e, &mut r, &lease, StopAfter::Report).is_err());
        let (writer, prefix) =
            JournalWriter::open_existing(directory.join("journal.bin"), 8).unwrap();
        let RecordAction::Register(order) = prefix[0].action() else {
            panic!()
        };
        assert_eq!(
            replay(NonZeroUsize::MIN, &prefix)
                .unwrap()
                .get(order.client_order_id())
                .unwrap()
                .status(),
            OrderStatus::PendingCancel
        );
        assert!(!directory.join("completion.json").exists());
        assert_eq!(
            r.registry()
                .active_reservation()
                .unwrap()
                .reserved_sell_lots(),
            100000
        );
        drop(writer);
        drop(r);
        let r = lab.reopen();
        let receipt = e.recover(&r, &lease).unwrap();
        assert_eq!(
            receipt["report"]["settlement"]["terminal_status"],
            "CANCELLED"
        );
        assert_eq!(receipt["actual_reserved_sell_lots"], 100000);
    }
}
