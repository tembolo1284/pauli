use pauli_intent::{budget::PilotBudget, context::BalanceEvidence, market::ioc::Snapshot};
use pauli_submit::market_drill::{SCOPE, Sample, consume, recover, reserve};
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Run(PathBuf);
impl Run {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "pauli-paper-btc-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Run {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sample(at: u64) -> Sample {
    let mut snapshot: Snapshot =
        serde_json::from_str(include_str!("../../pauli-intent/fixtures/btc-ioc.json")).unwrap();
    let b = &mut snapshot.book;
    b.bid_price = "49999.99".into();
    b.ask_price = "50000.00".into();
    b.ask_size = "0.0008".into();
    b.requested_at_ms = at + 1;
    b.venue_time_ms = at + 2;
    b.received_at_ms = at + 3;
    Sample {
        snapshot,
        quote_step: "0.01".into(),
        quote_max: "2000".into(),
        base_max: "1".into(),
        auction: false,
        view_only: false,
        wallet: "paper-usd".into(),
        balances: vec![BalanceEvidence {
            portfolio_id: SCOPE.into(),
            currency: "USD".into(),
            available: "40.40".into(),
            held: "0".into(),
        }],
        wallet_ms: at,
        preview_ms: at + 4,
        reviewed_ms: at + 5,
        fixture: json!({"product_id":"BTC-USD","side":"BUY","preview_id":format!("paper-{at}"),
            "is_max":false,"errs":[],"warning":[],"quote_size":"40","base_size":"0.0008",
            "est_average_filled_price":"50000","commission_total":"0.36","order_total":"40.36"})
        .to_string(),
    }
}
fn edit(s: &mut Sample, key: &str, val: Value) {
    let mut v: Value = serde_json::from_str(&s.fixture).unwrap();
    v[key] = val;
    s.fixture = v.to_string();
}

#[test]
fn one_use_and_no_release() {
    let d = Run::new();
    let hold = reserve(&d.0, &sample(1000)).unwrap();
    assert_eq!(hold.held_cents, 4040);
    assert!(!hold.consumed);
    assert_eq!(recover(&d.0).unwrap(), hold);
    assert!(reserve(&d.0, &sample(1200)).is_err());
    assert!(consume(&d.0, "wrong", &sample(1400)).is_err());
    let done = consume(&d.0, &hold.binding, &sample(1500)).unwrap();
    assert!(done.consumed);
    assert_eq!(done.held_cents, 4040);
    assert!(consume(&d.0, &hold.binding, &sample(1600)).is_err());
    assert!(reserve(&d.0, &sample(1700)).is_err());
    assert_eq!(recover(&d.0).unwrap(), done);
    assert!(PilotBudget::from_usd("40.36").is_err());
}
#[test]
fn reject_wallet_time_and_market_drift() {
    let d = Run::new();
    let changes: &[fn(&mut Sample)] = &[
        |s| s.wallet = "other".into(),
        |s| s.balances[0].currency = "USDC".into(),
        |s| s.balances[0].held = "0.01".into(),
        |s| s.balances[0].available = "40.399999999".into(),
        |s| s.balances[0].portfolio_id = "other".into(),
        |s| s.balances.push(s.balances[0].clone()),
        |s| s.snapshot.product.product_id = "ETH-USD".into(),
        |s| s.snapshot.product.limit_only = true,
        |s| s.snapshot.book.ask_size = "0.00079999".into(),
        |s| s.quote_step = "0.05".into(),
        |s| s.quote_max = "40.35".into(),
        |s| s.base_max = "0.00079".into(),
        |s| s.auction = true,
        |s| s.view_only = true,
        |s| s.preview_ms = s.wallet_ms,
        |s| s.snapshot.book.requested_at_ms = u64::MAX,
        |s| s.reviewed_ms += 5000,
        |s| s.snapshot.book.ask_price = "49999.99".into(),
    ];
    for (i, change) in changes.iter().enumerate() {
        let mut s = sample(1000);
        change(&mut s);
        assert!(reserve(&d.0, &s).is_err(), "case {i}");
        assert!(!d.0.join("btc-paper-hold.json").exists());
    }
}
#[test]
fn fee_and_principal_are_independent() {
    let d = Run::new();
    for (key, val) in [
        ("commission_total", json!("0.35")),
        ("quote_size", json!("39.99")),
        ("order_total", json!("40.40")),
        ("warning", json!(["x"])),
        ("side", json!("SELL")),
        ("product_id", json!("ETH-USD")),
        ("is_max", json!(true)),
    ] {
        let mut s = sample(1000);
        edit(&mut s, key, val);
        assert!(reserve(&d.0, &s).is_err(), "{key}");
    }
}
#[test]
fn changes_and_expiry_keep_the_hold() {
    let d = Run::new();
    let h = reserve(&d.0, &sample(1000)).unwrap();
    let mut repeat = sample(1500);
    edit(&mut repeat, "preview_id", json!("paper-1000"));
    let mut more = sample(1500);
    more.balances[0].available = "100".into();
    let mut drift = sample(1500);
    drift.quote_step = "0.001".into();
    let mut moved = sample(1500);
    moved.snapshot.book.ask_price = "50001".into();
    for s in [
        sample(990),
        sample(1005),
        sample(6000),
        repeat,
        more,
        drift,
        moved,
    ] {
        assert!(consume(&d.0, &h.binding, &s).is_err());
        assert_eq!(recover(&d.0).unwrap(), h);
    }
    assert!(consume(&d.0, &h.binding, &sample(5999)).unwrap().consumed);
}
#[test]
fn tampered_or_orphaned_records_block() {
    let d = Run::new();
    let h = reserve(&d.0, &sample(1000)).unwrap();
    consume(&d.0, &h.binding, &sample(2000)).unwrap();
    let used = d.0.join("btc-paper-use.json");
    let bytes = fs::read(&used).unwrap();
    fs::write(&used, b"{}").unwrap();
    assert!(recover(&d.0).is_err());
    assert!(consume(&d.0, &h.binding, &sample(3000)).is_err());
    fs::write(used, bytes).unwrap();
    fs::remove_file(d.0.join("btc-paper-hold.json")).unwrap();
    assert!(recover(&d.0).is_err());
    assert!(reserve(&d.0, &sample(1000)).is_err());
}
#[test]
fn concurrent_consumers_get_one_success() {
    let d = Run::new();
    let h = reserve(&d.0, &sample(1000)).unwrap();
    std::thread::scope(|scope| {
        let run = || consume(&d.0, &h.binding, &sample(2000)).is_ok();
        let a = scope.spawn(run);
        let b = scope.spawn(run);
        assert_ne!(a.join().unwrap(), b.join().unwrap());
    });
    assert!(recover(&d.0).unwrap().consumed);
}
#[test]
fn rounded_estimate_never_rounds_cash() {
    let d = Run::new();
    let mut s = sample(1000);
    edit(
        &mut s,
        "est_average_filled_price",
        json!("49999.9999999999999"),
    );
    reserve(&d.0, &s).unwrap();
    let mut below = sample(1500);
    edit(
        &mut below,
        "est_average_filled_price",
        json!("49999.999999999999"),
    );
    assert!(reserve(&Run::new().0, &below).is_err());
}
