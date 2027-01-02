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

mod outcomes {
    use super::*;
    use cash::{Action::*, CashReceipt, Fill, Status, Terminal, reconcile};

    fn ready() -> (Run, CashReceipt) {
        let d = wallet();
        let hold = cash::reserve(&d.0, &funded(10000)).unwrap();
        let used = cash::consume(&d.0, &hold, &funded(11000)).unwrap();
        (d, used)
    }
    fn report(u: &CashReceipt, n: u64) -> Terminal {
        Terminal {
            use_tip: u.balance.tip.clone(),
            client_order_id: u.client_order_id.clone(),
            status: if n == 2 {
                Status::Filled
            } else {
                Status::Cancelled
            },
            fills: (1..=n)
                .map(|id| Fill {
                    id,
                    lots: 40000,
                    price_ticks: 5000000,
                    fee_cents: 18,
                })
                .collect(),
            principal_cents: 2000 * n,
            fees_cents: 18 * n,
            usd_after_cents: 17537 - 2018 * n,
            btc_after_lots: 100000 + 40000 * n,
        }
    }
    #[test]
    fn unknown_never_releases_or_reopens() {
        let d = wallet();
        let h = cash::reserve(&d.0, &funded(10000)).unwrap();
        assert!(reconcile(&d.0, &h.balance.tip, Inspect).is_err());
        let u = cash::consume(&d.0, &h, &funded(11000)).unwrap();
        let a = reconcile(&d.0, &u.balance.tip, Inspect).unwrap();
        assert_eq!(
            (a.free_cents, a.held_cents, a.released_cents),
            (13497, 4040, 0)
        );
        assert_eq!(a.tip, u.balance.tip);
        assert!(cash::consume(&d.0, &h, &funded(12000)).is_err());
        assert!(!d.0.join(DIR).join("outcome.json").exists());
    }
    #[test]
    fn full_partial_cancel_and_reject() {
        for (n, reject, debit, release, free) in [
            (2, false, 4036, 4, 13501),
            (1, false, 2018, 2022, 15519),
            (0, false, 0, 4040, 17537),
            (0, true, 0, 4040, 17537),
        ] {
            let (d, u) = ready();
            let tip = &u.balance.tip;
            let mut t = report(&u, n);
            if reject {
                t.status = Status::Rejected
            }
            let a = reconcile(&d.0, tip, Record(&t)).unwrap();
            assert_eq!(
                (a.debit_cents, a.released_cents, a.free_cents),
                (debit, release, free)
            );
            assert_eq!((a.held_cents, a.credited_lots), (0, n * 40000));
            assert_eq!(reconcile(&d.0, tip, Record(&t)).unwrap(), a);
            assert_eq!(reconcile(&d.0, tip, RecoverAt(&a.tip)).unwrap(), a);
            assert!(reconcile(&d.0, tip, RecoverAt(tip)).is_err());
            assert!(cash::recover(&d.0).is_err());
            assert!(cash::reserve(&d.0, &funded(15000)).is_err());
            let doc = value(&d.0.join(DIR).join("outcome.json"));
            assert_eq!(doc["submission_requests"], 0);
            assert_eq!(doc["trading_authorized"], false);
        }
    }
    #[test]
    fn invalid_terminal_keeps_hold() {
        let (d, u) = ready();
        let tip = &u.balance.tip;
        let f = report(&u, 2);
        assert!(reconcile(&d.0, "foreign", Record(&f)).is_err());
        for i in 0..12 {
            let mut t = f.clone();
            match i {
                0 => t.use_tip.clear(),
                1 => t.client_order_id.clear(),
                2 => t.fills[1].id = 1,
                3 => t.fills[0].price_ticks += 1,
                4 => t.fees_cents += 1,
                5 => t.usd_after_cents += 1,
                6 => t.btc_after_lots += 1,
                7 => t.status = Status::Rejected,
                8 => t.status = Status::Cancelled,
                9 => t.fills[1].lots = u64::MAX,
                10 => {
                    t.fills[0].fee_cents += 1;
                    t.fees_cents += 1;
                    t.usd_after_cents -= 1;
                }
                _ => t.principal_cents = 3999,
            }
            assert!(reconcile(&d.0, tip, Record(&t)).is_err(), "case {i}");
            assert_eq!(reconcile(&d.0, tip, Inspect).unwrap().held_cents, 4040);
        }
    }
    #[test]
    fn damaged_outcomes_block_recovery() {
        for name in [
            "outcome.json",
            "outcome.checkpoint",
            USED,
            "hold.checkpoint",
        ] {
            let (d, u) = ready();
            let tip = &u.balance.tip;
            let t = report(&u, 2);
            let a = reconcile(&d.0, tip, Record(&t)).unwrap();
            let p = d.0.join(DIR).join(name);
            fs::write(&p, b"{}").unwrap();
            assert!(reconcile(&d.0, tip, RecoverAt(&a.tip)).is_err());
            fs::remove_file(&p).unwrap();
            assert!(reconcile(&d.0, tip, Record(&t)).is_err());
            assert!(!p.exists());
        }
    }
    #[test]
    fn saved_tip_detects_lost_outcome_pair() {
        let (d, u) = ready();
        let tip = &u.balance.tip;
        let a = reconcile(&d.0, tip, Record(&report(&u, 2))).unwrap();
        for name in ["outcome.json", "outcome.checkpoint"] {
            fs::remove_file(d.0.join(DIR).join(name)).unwrap();
        }
        assert!(reconcile(&d.0, tip, RecoverAt(&a.tip)).is_err());
    }
    #[test]
    fn conflicting_terminals_have_one_winner() {
        let (d, u) = ready();
        let tip = &u.balance.tip;
        std::thread::scope(|s| {
            let a = s.spawn(|| reconcile(&d.0, tip, Record(&report(&u, 2))).is_ok());
            let b = s.spawn(|| reconcile(&d.0, tip, Record(&report(&u, 0))).is_ok());
            assert_ne!(a.join().unwrap(), b.join().unwrap());
        });
        let a = reconcile(&d.0, tip, Inspect).unwrap();
        let other = if a.debit_cents == 0 { 2 } else { 0 };
        assert!(reconcile(&d.0, tip, Record(&report(&u, other))).is_err());
        assert_eq!(reconcile(&d.0, tip, Inspect).unwrap(), a);
    }
    #[test]
    fn lost_terminal_reply() {
        const KEY: &str = "PAULI_TEST_SYNTHETIC_CLOSE";
        if let Some(p) = std::env::var_os(KEY) {
            let path = PathBuf::from(p);
            let u = cash::recover(&path).unwrap();
            reconcile(&path, &u.balance.tip, Record(&report(&u, 2))).unwrap();
            std::process::exit(73);
        }
        let (d, u) = ready();
        let s = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "cash_tests::outcomes::lost_terminal_reply",
                "--test-threads=1",
            ])
            .env(KEY, &d.0)
            .status()
            .unwrap();
        assert_eq!(s.code(), Some(73));
        let a = reconcile(&d.0, &u.balance.tip, Inspect).unwrap();
        assert_eq!(
            (a.free_cents, a.debit_cents, a.held_cents),
            (13501, 4036, 0)
        );
    }
    // Compare two independent paper journals using the same synthetic evidence.
    #[test]
    fn shared_btc_cash_replay() {
        use riskrt_crypto::{
            Side,
            approval::TerminalOutcome as End,
            ledger::{
                BtcQuoteBuy, LedgerEnvironment, LedgerFill, LedgerScope, LedgerTerminalEvidence,
                USD_ATOMS_PER_CENT as C,
                durable::{DurableSpotLedger as Book, LedgerGenesis},
            },
        };
        for n in 0..=2 {
            let (d, u) = ready();
            let t = report(&u, n);
            let at = &u.balance.tip;
            let p = d.0.join("spot.riskl");
            let s = LedgerScope {
                environment: LedgerEnvironment::Paper,
                venue: "coinbase-paper".into(),
                account_id: "paper-usd".into(),
                portfolio_id: SCOPE.into(),
            };
            let a = funded(10000).snapshot.assets[&Btc];
            let units = a.units;
            let start = 175379999_u128 * C / 10000;
            let mut b = Book::create(
                &p,
                LedgerGenesis {
                    scope: s.clone(),
                    cash_usd_atoms: start,
                    products: [(Btc, units)].into(),
                    balances: [(Btc, a.position_lots.into())].into(),
                    history_capacity: 16,
                },
            )
            .unwrap();
            let q = BtcQuoteBuy {
                scope: s.clone(),
                approval_id: u.approval_id.clone(),
                client_order_id: u.client_order_id.clone(),
                fingerprint: u.balance.journal.binding.clone(),
                principal: 4000 * C,
                fee_cap: 36 * C,
                hold: 4040 * C,
            };
            let r = b.reserve_btc_quote(q.clone()).unwrap();
            let open = reconcile(&d.0, at, Inspect).unwrap();
            assert_eq!(r.hold.held_usd_atoms, u128::from(open.held_cents) * C);
            for f in &t.fills {
                b.apply_fill(LedgerFill {
                    scope: s.clone(),
                    client_order_id: t.client_order_id.clone(),
                    fingerprint: q.fingerprint.clone(),
                    execution_id: f.id.to_string(),
                    asset: Btc,
                    side: Side::Buy,
                    units,
                    lots: f.lots,
                    fill_ticks: f.price_ticks,
                    quote_usd_atoms: 2000 * C,
                    fee_usd_atoms: u128::from(f.fee_cents) * C,
                    executed_at: 12,
                })
                .unwrap();
            }
            drop(b);
            let mut b = Book::recover(&p, &s).unwrap();
            assert_eq!(b.reserve_btc_quote(q.clone()).unwrap(), r);
            assert_eq!(
                b.view().unwrap().risk_available_usd_cents,
                u128::from(open.free_cents)
            );
            let out = reconcile(&d.0, at, Record(&t)).unwrap();
            let end = b
                .reconcile_terminal(LedgerTerminalEvidence {
                    scope: s.clone(),
                    client_order_id: t.client_order_id,
                    fingerprint: q.fingerprint,
                    terminal_id: "terminal".into(),
                    outcome: if n == 2 { End::Filled } else { End::Cancelled },
                    cumulative_filled_lots: 40000 * n,
                    cumulative_quote_usd_atoms: u128::from(t.principal_cents) * C,
                    cumulative_fee_usd_atoms: u128::from(t.fees_cents) * C,
                    terminal_at: 13,
                })
                .unwrap();
            assert_eq!(
                end.released_hold.held_usd_atoms,
                u128::from(out.released_cents) * C
            );
            drop(b);
            let v = Book::recover(&p, &s).unwrap().view().unwrap();
            assert_eq!(reconcile(&d.0, at, RecoverAt(&out.tip)).unwrap(), out);
            assert!(v.is_idle());
            assert_eq!(v.cash_usd_atoms, start - u128::from(out.debit_cents) * C);
            assert_eq!(v.risk_available_usd_cents, u128::from(out.free_cents));
            assert_eq!(
                v.asset(Btc).unwrap().position_atoms,
                u128::from(t.btc_after_lots)
            );
        }
    }
}
