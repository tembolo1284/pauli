use super::*;
use pauli_submit::market_drill::bound::cash::Ledger;
use quote::cash;
use sha2::{Digest, Sha256};
use std::{
    os::unix::fs::{PermissionsExt, symlink},
    process::Command,
};

const DIR: &str = "btc-market-cash-v1";
const HOLD: &str = "btc-paper-hold.json";
const USED: &str = "btc-paper-use.json";

fn wallet() -> Run {
    let d = Run::new();
    fs::set_permissions(&d.0, fs::Permissions::from_mode(0o700)).unwrap();
    d
}
fn funded(at: u64) -> Frame {
    let mut f = frame(at);
    f.sample.balances[0].available = "175.379999".into();
    f.snapshot.available_usd_cents = 17537;
    f
}
fn value(path: &std::path::Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn holds_once_and_recovers_without_supplied_frames() {
    let d = wallet();
    assert!(cash::recover(&d.0).is_err());
    assert!(!d.0.join(DIR).exists());
    let mut bad = funded(10000);
    bad.policy.enabled = false;
    assert!(cash::reserve(&d.0, &bad).is_err());
    assert!(!d.0.join(DIR).exists());
    let h = cash::reserve(&d.0, &funded(10000)).unwrap();
    assert_eq!(h.balance.opening_cents, 17537);
    assert_eq!(h.balance.free_cents, 13497);
    assert_eq!(h.balance.journal.held_cents, 4040);
    assert_eq!(h.balance.journal.binding, h.balance.tip);
    assert_eq!(h.expires_ms, 14000);
    assert_eq!(cash::recover_at(&d.0, &h.balance.tip).unwrap(), h);
    assert!(cash::reserve(&d.0, &funded(11000)).is_err());
    let v = cash::consume(&d.0, &h, &funded(11000)).unwrap();
    assert!(v.balance.journal.consumed);
    assert_eq!(v.balance.journal.binding, h.balance.tip);
    assert_ne!(v.balance.tip, h.balance.tip);
    assert_eq!(v.balance.journal.held_cents, 4040);
    assert_eq!(v.balance.free_cents, h.balance.free_cents);
    assert_eq!(cash::recover(&d.0).unwrap(), v);
    assert!(cash::consume(&d.0, &h, &funded(12000)).is_err());
    assert!(cash::reserve(&d.0, &funded(12000)).is_err());
    let doc = value(&d.0.join(DIR).join(USED));
    assert_eq!(doc["parent"], h.balance.tip);
    assert_eq!(doc["cash_reservation"]["released"], false);
    assert_eq!(doc["cash_reservation"]["riskrt_ledger_updated"], false);
    assert_eq!(
        doc["portfolio_review"]["paper_quote"]["ledger_reservation"],
        true
    );
    assert_eq!(doc["riskrt_approved"], false);
    assert_eq!(doc["submission_requests"], 0);
    assert_eq!(doc["trading_authorized"], false);
}

#[test]
fn bad_refresh_and_receipt_do_not_change_the_hold() {
    let d = wallet();
    let a = frame(10000);
    let h = cash::reserve(&d.0, &a).unwrap();
    assert_eq!(h.balance.free_cents, 0);
    let mut wrong = cash::recover(&d.0).unwrap();
    wrong.balance.free_cents = 1;
    assert!(cash::consume(&d.0, &wrong, &frame(11000)).is_err());
    let mut changed = frame(11000);
    changed
        .snapshot
        .assets
        .get_mut(&Eth)
        .unwrap()
        .available_lots += 1;
    let mut dup = frame(11000);
    dup.sample.fixture = a.sample.fixture.clone();
    let mut disabled = frame(11000);
    disabled.policy.enabled = false;
    for f in [
        frame(13995),
        frame(10500),
        funded(11000),
        changed,
        dup,
        disabled,
    ] {
        assert!(cash::consume(&d.0, &h, &f).is_err());
        assert_eq!(cash::recover(&d.0).unwrap(), h);
        assert!(!d.0.join(DIR).join(USED).exists());
    }
    assert!(
        cash::consume(&d.0, &h, &frame(13994))
            .unwrap()
            .balance
            .journal
            .consumed
    );
}

#[test]
fn missing_half_of_either_transition_blocks_reuse() {
    for name in [HOLD, "hold.checkpoint", USED, "use.checkpoint"] {
        let d = wallet();
        let h = cash::reserve(&d.0, &frame(10000)).unwrap();
        if name == USED || name == "use.checkpoint" {
            cash::consume(&d.0, &h, &frame(11000)).unwrap();
        }
        let path = d.0.join(DIR).join(name);
        fs::remove_file(&path).unwrap();
        assert!(cash::recover(&d.0).is_err());
        assert!(cash::consume(&d.0, &h, &frame(12000)).is_err());
        assert!(cash::reserve(&d.0, &frame(12000)).is_err());
        assert!(!path.exists());
    }
}

#[test]
fn external_tip_detects_rollback_of_the_entire_use_pair() {
    let d = wallet();
    let h = cash::reserve(&d.0, &frame(10000)).unwrap();
    let v = cash::consume(&d.0, &h, &frame(11000)).unwrap();
    for name in [USED, "use.checkpoint"] {
        fs::remove_file(d.0.join(DIR).join(name)).unwrap();
    }
    assert!(cash::recover_at(&d.0, &v.balance.tip).is_err());
}

#[test]
fn matching_local_checksums_do_not_override_risk_replay() {
    let d = wallet();
    let h = cash::reserve(&d.0, &frame(10000)).unwrap();
    let path = d.0.join(DIR).join(HOLD);
    let cp = d.0.join(DIR).join("hold.checkpoint");
    let mut doc = value(&path);
    let mut seal = value(&cp);
    doc.as_object_mut().unwrap().remove("sha256");
    doc["portfolio_review"]["stress_lots"] = json!(1);
    let sum = format!("{:x}", Sha256::digest(serde_json::to_vec(&doc).unwrap()));
    doc["sha256"] = json!(sum);
    seal["record"] = json!(sum);
    fs::write(path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
    fs::write(cp, serde_json::to_vec_pretty(&seal).unwrap()).unwrap();
    assert!(cash::recover(&d.0).is_err());
    assert!(cash::consume(&d.0, &h, &frame(11000)).is_err());
}

#[test]
fn malformed_or_duplicate_inputs_fail_closed() {
    let d = wallet();
    cash::reserve(&d.0, &frame(10000)).unwrap();
    let p = d.0.join(DIR).join(HOLD);
    let orig = value(&p);
    for field in ["units", "product", "order_cents"] {
        let mut bad = orig.clone();
        bad["portfolio_review"]["assets"][0][field] = Value::Null;
        fs::write(&p, serde_json::to_vec(&bad).unwrap()).unwrap();
        assert!(cash::recover(&d.0).is_err());
    }
    let mut dup = orig.clone();
    dup["portfolio_review"]["assets"][1] = orig["portfolio_review"]["assets"][0].clone();
    fs::write(&p, serde_json::to_vec(&dup).unwrap()).unwrap();
    assert!(cash::recover(&d.0).is_err());
    fs::write(p, b"{").unwrap();
    assert!(cash::recover(&d.0).is_err());
}

#[test]
fn copied_directory_and_foreign_receipts_are_refused() {
    let a = wallet();
    let b = wallet();
    let h = cash::reserve(&a.0, &frame(10000)).unwrap();
    let other = cash::reserve(&b.0, &frame(10000)).unwrap();
    assert_eq!(h.approval_id, other.approval_id);
    assert_ne!(h.balance.tip, other.balance.tip);
    assert!(cash::consume(&b.0, &h, &frame(11000)).is_err());
    for name in [HOLD, "hold.checkpoint"] {
        fs::copy(a.0.join(DIR).join(name), b.0.join(DIR).join(name)).unwrap();
    }
    assert!(cash::recover(&b.0).is_err());
    assert!(quote::recover(&a.0.join(DIR), &frame(10000), None).is_err());
}

#[test]
fn interrupted_creation_or_nonregular_files_stop_recovery() {
    let d = wallet();
    let slot = d.0.join(DIR);
    fs::create_dir(&slot).unwrap();
    fs::set_permissions(&slot, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(cash::recover(&d.0).is_err());
    assert!(cash::reserve(&d.0, &frame(10000)).is_err());
    let d = wallet();
    cash::reserve(&d.0, &frame(10000)).unwrap();
    let slot = d.0.join(DIR);
    let tmp = slot.join(".pauli-interrupted.tmp");
    fs::write(&tmp, b"x").unwrap();
    assert!(cash::recover(&d.0).is_err());
    fs::remove_file(tmp).unwrap();
    symlink(slot.join(HOLD), slot.join(USED)).unwrap();
    assert!(cash::recover(&d.0).is_err());
    fs::remove_file(slot.join(USED)).unwrap();
    fs::hard_link(slot.join(HOLD), d.0.join("extra")).unwrap();
    assert!(cash::recover(&d.0).is_err());
}

#[test]
fn exclusive_slot_and_one_winner() {
    let d = wallet();
    std::thread::scope(|s| {
        let f = || cash::reserve(&d.0, &frame(10000)).is_ok();
        let a = s.spawn(f);
        let b = s.spawn(f);
        assert_ne!(a.join().unwrap(), b.join().unwrap());
    });
    let lease = Ledger::open(&d.0).unwrap();
    assert!(cash::recover(&d.0).is_err());
    drop(lease);
    let h = cash::recover(&d.0).unwrap();
    std::thread::scope(|s| {
        let f = || cash::consume(&d.0, &h, &frame(11000)).is_ok();
        let a = s.spawn(f);
        let b = s.spawn(f);
        assert_ne!(a.join().unwrap(), b.join().unwrap());
    });
    assert!(cash::recover(&d.0).unwrap().balance.journal.consumed);
}

#[test]
fn restart_after_process_exit() {
    const KEY: &str = "PAULI_TEST_BTC_CASH_CHILD";
    if let Some(p) = std::env::var_os(KEY) {
        let p = PathBuf::from(p);
        if p.join(DIR).exists() {
            let hold = cash::recover(&p).unwrap();
            cash::consume(&p, &hold, &funded(11000)).unwrap();
        } else {
            cash::reserve(&p, &funded(10000)).unwrap();
        }
        let _lease = Ledger::open(&p).unwrap();
        std::process::exit(73);
    }
    let d = wallet();
    for used in [false, true] {
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "cash_tests::restart_after_process_exit",
                "--test-threads=1",
            ])
            .env(KEY, &d.0)
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(73));
        let state = cash::recover(&d.0).unwrap();
        assert_eq!(state.balance.journal.consumed, used);
        assert_eq!(state.balance.free_cents, 13497);
        assert_eq!(state.balance.journal.held_cents, 4040);
        assert!(cash::reserve(&d.0, &funded(12000)).is_err());
    }
}
