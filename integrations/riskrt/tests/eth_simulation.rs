#[path = "../examples/support/eth_fixture.rs"]
mod f;

use pauli_core::{
    journal::{JournalWriter, read_records},
    lifecycle::OrderStatus,
    replay::{RecordAction, ReplayRecord, replay},
};
use pauli_riskrt_demo::eth_binding::{
    ETH_FIXTURE_PORTFOLIO, FreshEvidence, Proposal, inspect, reserve,
    simulation::{FixtureAdmission, FixtureExecution, Scenario, StopAfter},
};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_pauli::durable::DurableReviewer;
use serde_json::Value;
use std::{
    fs,
    num::NonZeroUsize,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

const KINDS: [&str; 4] = ["passive-buy", "ioc-buy", "passive-sell", "ioc-sell"];

struct Lab {
    root: PathBuf,
    lease: PortfolioLease,
}

impl Lab {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "pauli-eth-simulation-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let lease = PortfolioLease::acquire(&root, ETH_FIXTURE_PORTFOLIO).unwrap();
        Self { root, lease }
    }

    fn reserve(&self, p: &Proposal) -> DurableReviewer {
        let mut r =
            DurableReviewer::create(self.root.join("risk.bin"), ETH_FIXTURE_PORTFOLIO, 16).unwrap();
        let (policy, snapshot) = f::risk();
        reserve(p, &mut r, &self.lease, &policy, &snapshot, f::NOW).unwrap();
        r
    }

    fn recover(&self) -> DurableReviewer {
        DurableReviewer::recover(self.root.join("risk.bin"), ETH_FIXTURE_PORTFOLIO).unwrap()
    }

    fn bytes(&self) -> Vec<(String, Vec<u8>)> {
        let mut files = vec![(
            "risk.bin".to_string(),
            fs::read(self.root.join("risk.bin")).unwrap(),
        )];
        let path = self.root.join("order");
        if path.exists() {
            for entry in fs::read_dir(path).unwrap() {
                let entry = entry.unwrap();
                files.push((
                    entry.file_name().into_string().unwrap(),
                    fs::read(entry.path()).unwrap(),
                ));
            }
        }
        files.sort_by(|a, b| a.0.cmp(&b.0));
        files
    }

    fn execute(
        &self,
        p: &Proposal,
        r: &mut DurableReviewer,
        scenario: Scenario,
        stop: StopAfter,
    ) -> Result<Value, Box<dyn std::error::Error>> {
        let (policy, snapshot) = f::risk();
        FixtureExecution {
            directory: &self.root.join("order"),
            proposal: p,
            scenario,
        }
        .execute(
            r,
            &self.lease,
            FixtureAdmission {
                policy: &policy,
                risk_snapshot: &snapshot,
                fresh: FreshEvidence {
                    market: &f::market(f::FRESH),
                    inventory: &f::inventory(f::FRESH),
                    now_ms: f::FRESH,
                },
            },
            stop,
        )
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

fn proposal(kind: &str) -> Proposal {
    f::propose(
        "eth-simulation",
        &f::market(f::NOW),
        &f::inventory(f::NOW),
        f::controls(kind).unwrap(),
    )
    .unwrap()
}

#[test]
fn all_twelve_cases_replay_identically_and_hold_remains_consumed() {
    for (kind, n, cash) in [
        ("passive-buy", 7076, 5000),
        ("ioc-buy", 3534, 2500),
        ("passive-sell", 2000, 0),
        ("ioc-sell", 2000, 0),
    ] {
        for (scenario, filled) in [
            (Scenario::Full, n),
            (Scenario::Partial, n / 2),
            (Scenario::Zero, 0),
        ] {
            let lab = Lab::new();
            let p = proposal(kind);
            let mut r = lab.reserve(&p);
            let receipt = lab
                .execute(&p, &mut r, scenario, StopAfter::Complete)
                .unwrap();
            let s = &receipt["report"]["settlement"];
            assert_eq!(s["requested_lots"], n);
            assert_eq!(s["filled_lots"], filled);
            assert_eq!(s["canceled_lots"], n - filled);
            assert_eq!(
                s["terminal_status"],
                if filled == n { "FILLED" } else { "CANCELLED" }
            );
            assert_eq!(s["modeled_inventory"]["terminal_hold_base"], "0");
            assert_eq!(s["modeled_cash"]["terminal_hold_usd"], "0");
            assert_eq!(receipt["actual_reserved_usd_cents"], cash);
            assert_eq!(
                receipt["actual_reserved_sell_lots"],
                if cash == 0 { n } else { 0 }
            );
            assert_eq!(
                receipt["actual_pending_buy_lots"],
                if cash == 0 { 0 } else { n }
            );
            assert_eq!(receipt["hold_retained"], true);
            assert_eq!(receipt["trading_authorized"], false);
            assert_eq!(receipt["report"]["synthetic_attempts"], 1);
            for field in [
                "submission_requests",
                "ledger_postings",
                "reservation_releases",
            ] {
                assert_eq!(receipt["report"][field], 0);
            }
            let before = lab.bytes();
            assert!(
                lab.execute(&p, &mut r, scenario, StopAfter::Complete)
                    .is_err()
            );
            drop(r);
            let r = lab.recover();
            assert_eq!(
                inspect(&p, &r, &lab.lease).unwrap(),
                receipt["report"]["consumed_risk_receipt"]
            );
            let exec = FixtureExecution {
                directory: &lab.root.join("order"),
                proposal: &p,
                scenario,
            };
            assert_eq!(exec.recover(&r, &lab.lease).unwrap(), receipt);
            assert_eq!(lab.bytes(), before);
        }
    }
}

#[test]
fn every_retained_report_recovers_from_nonterminal_prefix() {
    for kind in KINDS {
        for scenario in [Scenario::Full, Scenario::Partial, Scenario::Zero] {
            let lab = Lab::new();
            let p = proposal(kind);
            let mut r = lab.reserve(&p);
            assert!(
                lab.execute(&p, &mut r, scenario, StopAfter::Report)
                    .is_err()
            );
            let path = lab.root.join("order");
            let records = read_records(path.join("journal.bin"), 8).unwrap();
            let state = replay(NonZeroUsize::MIN, &records).unwrap();
            let RecordAction::Register(order) = records[0].action() else {
                panic!("missing register")
            };
            let tracked = state.get(order.client_order_id()).unwrap();
            assert!(!matches!(
                tracked.status(),
                OrderStatus::Filled | OrderStatus::Cancelled
            ));
            assert!(!path.join("completion.json").exists());
            let risk = fs::read(lab.root.join("risk.bin")).unwrap();
            let report = fs::read(path.join("report.json")).unwrap();
            drop(r);
            let r = lab.recover();
            let exec = FixtureExecution {
                directory: &path,
                proposal: &p,
                scenario,
            };
            let receipt = exec.recover(&r, &lab.lease).unwrap();
            assert_eq!(
                receipt["journal_sequence"].as_u64().unwrap() as usize,
                records.len() + 1
            );
            assert_eq!(fs::read(path.join("report.json")).unwrap(), report);
            assert_eq!(fs::read(lab.root.join("risk.bin")).unwrap(), risk);
            let before = lab.bytes();
            assert_eq!(exec.recover(&r, &lab.lease).unwrap(), receipt);
            assert_eq!(lab.bytes(), before);
        }
    }
}

#[test]
fn missing_report_never_regenerated_at_any_ambiguous_boundary() {
    for stop in [StopAfter::Claimed, StopAfter::Consumed, StopAfter::Marker] {
        let lab = Lab::new();
        let p = proposal("ioc-buy");
        let mut r = lab.reserve(&p);
        assert!(lab.execute(&p, &mut r, Scenario::Full, stop).is_err());
        let before = lab.bytes();
        drop(r);
        let mut r = lab.recover();
        let exec = FixtureExecution {
            directory: &lab.root.join("order"),
            proposal: &p,
            scenario: Scenario::Full,
        };
        assert!(exec.recover(&r, &lab.lease).is_err());
        assert!(
            lab.execute(&p, &mut r, Scenario::Full, StopAfter::Complete)
                .is_err()
        );
        assert_eq!(
            inspect(&p, &r, &lab.lease).unwrap()["risk_state"],
            if stop == StopAfter::Claimed {
                "Reserved"
            } else {
                "Consumed"
            }
        );
        assert!(!exec.directory.join("report.json").exists());
        assert!(!exec.directory.join("completion.json").exists());
        assert_eq!(lab.bytes(), before);
    }
}

#[test]
fn altered_claim_report_completion_or_journal_are_refused_without_repair() {
    for filename in [
        "claim.json",
        "report.json",
        "completion.json",
        "journal.bin",
    ] {
        let lab = Lab::new();
        let p = proposal("ioc-sell");
        let mut r = lab.reserve(&p);
        lab.execute(&p, &mut r, Scenario::Partial, StopAfter::Complete)
            .unwrap();
        drop(r);
        let r = lab.recover();
        let path = lab.root.join("order");
        let file = path.join(filename);
        if filename == "journal.bin" {
            let mut bytes = fs::read(&file).unwrap();
            bytes.pop();
            fs::write(file, bytes).unwrap();
        } else {
            let mut value: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            value["trading_authorized"] = Value::Bool(true);
            fs::write(file, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
        }
        let before = lab.bytes();
        let exec = FixtureExecution {
            directory: &path,
            proposal: &p,
            scenario: Scenario::Partial,
        };
        assert!(exec.recover(&r, &lab.lease).is_err());
        assert_eq!(lab.bytes(), before);
    }
}

#[test]
fn valid_framing_with_wrong_or_missing_send_prefix_is_refused() {
    for missing_marker in [false, true] {
        let lab = Lab::new();
        let p = proposal("passive-sell");
        let mut r = lab.reserve(&p);
        assert!(
            lab.execute(&p, &mut r, Scenario::Partial, StopAfter::Report)
                .is_err()
        );
        let path = lab.root.join("order");
        let journal = path.join("journal.bin");
        let records = read_records(&journal, 8).unwrap();
        fs::remove_file(&journal).unwrap();
        let mut writer = JournalWriter::create(&journal).unwrap();
        writer.append(&records[0]).unwrap();
        if !missing_marker {
            writer
                .append(&ReplayRecord::new(2, records[2].action().clone()))
                .unwrap();
        }
        drop(writer);
        let before = lab.bytes();
        let exec = FixtureExecution {
            directory: &path,
            proposal: &p,
            scenario: Scenario::Partial,
        };
        assert!(exec.recover(&r, &lab.lease).is_err());
        assert_eq!(lab.bytes(), before);
    }
}

#[test]
fn wrong_proposal_or_scenario_and_duplicate_path_cannot_create_attempt() {
    let lab = Lab::new();
    let p = proposal("passive-buy");
    let mut r = lab.reserve(&p);
    lab.execute(&p, &mut r, Scenario::Full, StopAfter::Complete)
        .unwrap();
    let before = lab.bytes();
    let path = lab.root.join("order");
    let another = proposal("ioc-buy");
    for (proposal, scenario) in [(&p, Scenario::Zero), (&another, Scenario::Full)] {
        let exec = FixtureExecution {
            directory: &path,
            proposal,
            scenario,
        };
        assert!(exec.recover(&r, &lab.lease).is_err());
    }
    let path = lab.root.join("different-order");
    let (policy, snapshot) = f::risk();
    let exec = FixtureExecution {
        directory: &path,
        proposal: &p,
        scenario: Scenario::Full,
    };
    assert!(
        exec.execute(
            &mut r,
            &lab.lease,
            FixtureAdmission {
                policy: &policy,
                risk_snapshot: &snapshot,
                fresh: FreshEvidence {
                    market: &f::market(f::FRESH),
                    inventory: &f::inventory(f::FRESH),
                    now_ms: f::FRESH
                },
            },
            StopAfter::Complete
        )
        .is_err()
    );
    assert!(!path.exists());
    assert_eq!(lab.bytes(), before);
}

#[test]
fn changed_market_leaves_only_claim_and_original_reservation() {
    let lab = Lab::new();
    let p = proposal("ioc-buy");
    let mut r = lab.reserve(&p);
    let before = fs::read(lab.root.join("risk.bin")).unwrap();
    let (policy, snapshot) = f::risk();
    let mut market = f::market(f::FRESH);
    market.book.ask_size = "0.000102".into();
    let path = lab.root.join("order");
    let exec = FixtureExecution {
        directory: &path,
        proposal: &p,
        scenario: Scenario::Full,
    };
    assert!(
        exec.execute(
            &mut r,
            &lab.lease,
            FixtureAdmission {
                policy: &policy,
                risk_snapshot: &snapshot,
                fresh: FreshEvidence {
                    market: &market,
                    inventory: &f::inventory(f::FRESH),
                    now_ms: f::FRESH
                },
            },
            StopAfter::Complete,
        )
        .is_err()
    );
    assert_eq!(fs::read(lab.root.join("risk.bin")).unwrap(), before);
    assert_eq!(
        inspect(&p, &r, &lab.lease).unwrap()["risk_state"],
        "Reserved"
    );
    assert_eq!(read_records(path.join("journal.bin"), 8).unwrap().len(), 1);
    assert!(!path.join("report.json").exists());
    assert!(exec.recover(&r, &lab.lease).is_err());
}

#[test]
fn lost_completion_can_be_rebuilt_but_missing_report_cannot() {
    let lab = Lab::new();
    let p = proposal("passive-buy");
    let mut r = lab.reserve(&p);
    let receipt = lab
        .execute(&p, &mut r, Scenario::Partial, StopAfter::Complete)
        .unwrap();
    let path = lab.root.join("order");
    let before = lab.bytes();
    fs::remove_file(path.join("completion.json")).unwrap();
    let exec = FixtureExecution {
        directory: &path,
        proposal: &p,
        scenario: Scenario::Partial,
    };
    assert_eq!(exec.recover(&r, &lab.lease).unwrap(), receipt);
    assert_eq!(lab.bytes(), before);
    fs::remove_file(path.join("report.json")).unwrap();
    let before = lab.bytes();
    assert!(exec.recover(&r, &lab.lease).is_err());
    assert_eq!(lab.bytes(), before);
}
