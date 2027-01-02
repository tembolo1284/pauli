use pauli_intent::{context::BalanceEvidence, market::ioc::Snapshot};
use pauli_riskrt_demo::market_binding::*;
use pauli_submit::market_drill::{self, SCOPE, Sample};
use riskrt_crypto::{
    Asset::{Btc, Eth},
    AssetState, Policy, ProductLimits, Snapshot as Risk, Units,
};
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
            "pauli-risk-btc-{}-{}",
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
    let mut snapshot: Snapshot = serde_json::from_str(include_str!(
        "../../../crates/pauli-intent/fixtures/btc-ioc.json"
    ))
    .unwrap();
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
fn frame(at: u64) -> Frame {
    let units = Units {
        quantity_atoms: 1,
        quantity_scale: 8,
        price_atoms: 1,
        price_scale: 2,
    };
    let lim = ProductLimits {
        units,
        max_order_lots: 81536,
        max_order_cents: 4118,
        max_position_cents: 9168,
    };
    let policy = Policy {
        enabled: true,
        version: 4,
        portfolio_id: SCOPE.into(),
        max_age_seconds: 3,
        max_price_deviation_bps: 100,
        fee_buffer_bps: 100,
        max_gross_position_cents: 10168,
        products: [(Btc, lim), (Eth, lim)].into(),
    };
    let btc = AssetState {
        units,
        position_lots: 100000,
        available_lots: 90000,
        mark_ticks: 5000000,
        mark_observed_at: at / 1000,
    };
    let eth = AssetState {
        position_lots: 1000000,
        available_lots: 0,
        mark_ticks: 100000,
        ..btc
    };
    let snapshot = Risk {
        version: at,
        portfolio_id: SCOPE.into(),
        observed_at: at / 1000,
        complete_and_idle: true,
        available_usd_cents: 4040,
        assets: [(Btc, btc), (Eth, eth)].into(),
    };
    Frame {
        sample: sample(at),
        policy,
        snapshot,
    }
}

#[test]
fn stressed_quote_and_single_use() {
    let d = Run::new();
    let a = frame(10000);
    let b = frame(11000);
    let h = reserve(&d.0, &a).unwrap();
    assert_eq!(h.held_cents, 4040);
    assert!(!h.consumed);
    assert_eq!(recover(&d.0, &a, None).unwrap(), h);
    let v: Value =
        serde_json::from_slice(&fs::read(d.0.join("btc-paper-hold.json")).unwrap()).unwrap();
    assert_eq!(v["portfolio_review"]["stress_lots"], 81536);
    assert_eq!(v["portfolio_review"]["stress_cents"], "4118");
    assert_eq!(v["portfolio_review"]["projected_gross_cents"], "10168");
    assert_eq!(v["riskrt_approved"], false);
    assert_eq!(v["trading_authorized"], false);
    assert_eq!(v["submission_requests"], 0);
    assert!(reserve(&d.0, &a).is_err());
    assert!(market_drill::recover(&d.0).is_err());
    assert!(recover(&d.0, &a, Some(&b)).is_err());
    let used = consume(&d.0, &a, &b).unwrap();
    assert!(used.consumed);
    assert_eq!(used.binding, h.binding);
    assert_eq!(used.held_cents, 4040);
    assert_eq!(recover(&d.0, &a, Some(&b)).unwrap(), used);
    assert!(consume(&d.0, &a, &b).is_err());
    assert!(recover(&d.0, &a, None).is_err());
}
#[test]
fn one_cent_one_lot_and_scope_refusals() {
    let d = Run::new();
    let cases: &[fn(&mut Frame)] = &[
        |f| f.policy.enabled = false,
        |f| f.snapshot.complete_and_idle = false,
        |f| f.policy.fee_buffer_bps = 99,
        |f| f.policy.max_gross_position_cents -= 1,
        |f| f.policy.products.get_mut(&Btc).unwrap().max_position_cents -= 1,
        |f| f.policy.products.get_mut(&Btc).unwrap().max_order_cents -= 1,
        |f| f.policy.products.get_mut(&Btc).unwrap().max_order_lots -= 1,
        |f| f.snapshot.available_usd_cents -= 1,
        |f| f.snapshot.available_usd_cents += 1,
        |f| f.snapshot.portfolio_id = "other".into(),
        |f| f.snapshot.observed_at -= 1,
        |f| f.snapshot.assets.get_mut(&Eth).unwrap().mark_observed_at -= 1,
        |f| {
            f.snapshot.assets.remove(&Eth);
        },
        |f| f.policy.max_price_deviation_bps = 10000,
        |f| f.snapshot.assets.get_mut(&Btc).unwrap().mark_ticks = 5100000,
        |f| {
            f.snapshot
                .assets
                .get_mut(&Btc)
                .unwrap()
                .units
                .quantity_scale = 7
        },
        |f| f.sample.base_max = "0.00081535".into(),
        |f| f.sample.balances[0].currency = "USDC".into(),
        |f| f.sample.fixture = "{}".into(),
        |f| f.sample.snapshot.product.product_id = "ETH-USD".into(),
    ];
    for (i, edit) in cases.iter().enumerate() {
        let mut f = frame(10000);
        edit(&mut f);
        assert!(reserve(&d.0, &f).is_err(), "case {i}");
        assert!(!d.0.join("btc-paper-hold.json").exists());
    }
}
#[test]
fn risk_clock_and_refresh_fail_closed() {
    let d = Run::new();
    let a = frame(10000);
    let h = reserve(&d.0, &a).unwrap();
    let mut policy = frame(11000);
    policy.policy.max_gross_position_cents += 1;
    let mut version = frame(11000);
    version.snapshot.version = a.snapshot.version;
    let mut shifted = frame(11000);
    shifted
        .snapshot
        .assets
        .get_mut(&Eth)
        .unwrap()
        .available_lots = 1;
    let mut over = frame(11000);
    over.snapshot.assets.get_mut(&Eth).unwrap().mark_ticks += 1;
    let mut kill = frame(11000);
    kill.policy.enabled = false;
    for b in [
        frame(10500),
        frame(14000),
        policy,
        version,
        shifted,
        over,
        kill,
    ] {
        assert!(consume(&d.0, &a, &b).is_err());
        assert_eq!(recover(&d.0, &a, None).unwrap(), h);
    }
    assert!(consume(&d.0, &a, &frame(13994)).unwrap().consumed);
}
#[test]
fn replay_binds_inputs_even_when_results_match() {
    let d = Run::new();
    let (a, b) = (frame(10000), frame(11000));
    reserve(&d.0, &a).unwrap();
    let mut different = a.clone();
    different
        .policy
        .products
        .get_mut(&Eth)
        .unwrap()
        .max_order_cents += 1;
    assert!(recover(&d.0, &different, None).is_err());
    consume(&d.0, &a, &b).unwrap();
    let mut changed = b.clone();
    changed.snapshot.version += 1;
    assert!(recover(&d.0, &a, Some(&changed)).is_err());
    let path = d.0.join("btc-paper-use.json");
    let mut bytes = fs::read(&path).unwrap();
    bytes.push(b' ');
    fs::write(path, bytes).unwrap();
    assert!(recover(&d.0, &a, Some(&b)).is_err());
    assert!(consume(&d.0, &a, &b).is_err());
}
#[test]
fn v1_and_v2_cannot_share_a_hold() {
    let d = Run::new();
    let a = frame(10000);
    market_drill::reserve(&d.0, &a.sample).unwrap();
    assert!(reserve(&d.0, &a).is_err());
    assert!(consume(&d.0, &a, &frame(11000)).is_err());
    assert!(!market_drill::recover(&d.0).unwrap().consumed);
}
#[test]
fn only_one_consumer_wins() {
    let d = Run::new();
    let (a, b) = (frame(10000), frame(11000));
    reserve(&d.0, &a).unwrap();
    std::thread::scope(|s| {
        let run = || consume(&d.0, &a, &b).is_ok();
        let x = s.spawn(run);
        let y = s.spawn(run);
        assert_ne!(x.join().unwrap(), y.join().unwrap());
    });
    assert!(recover(&d.0, &a, Some(&b)).unwrap().consumed);
}

#[test]
fn quote_only_approval_has_one_paper_use_and_no_live_authority() {
    let d = Run::new();
    let (a, b) = (frame(10000), frame(11000));
    let h = quote::reserve(&d.0, &a).unwrap();
    assert_eq!(h.journal.held_cents, 4040);
    assert_eq!(h.expires_ms, 14000);
    assert_ne!(h.approval_id, h.client_order_id);
    assert!(!h.journal.consumed);
    assert_eq!(quote::recover(&d.0, &a, None).unwrap(), h);
    assert!(quote::reserve(&d.0, &a).is_err());
    assert!(quote::consume(&d.0, &a, &b, &h.client_order_id).is_err());
    assert!(!d.0.join("btc-paper-use.json").exists());
    let used = quote::consume(&d.0, &a, &b, &h.approval_id).unwrap();
    assert!(used.journal.consumed);
    assert_eq!(used.approval_id, h.approval_id);
    assert_eq!(used.journal.binding, h.journal.binding);
    assert_eq!(used.journal.held_cents, 4040);
    assert_eq!(quote::recover(&d.0, &a, Some(&b)).unwrap(), used);
    assert!(quote::recover(&d.0, &a, None).is_err());
    assert!(quote::consume(&d.0, &a, &b, &h.approval_id).is_err());
    let v: Value =
        serde_json::from_slice(&fs::read(d.0.join("btc-paper-use.json")).unwrap()).unwrap();
    let paper = &v["portfolio_review"]["paper_quote"];
    assert_eq!(paper["consumed"], true);
    assert_eq!(paper["approval_id"], h.approval_id);
    assert_eq!(paper["expires_ms"], 14000);
    assert_eq!(paper["ledger_reservation"], false);
    assert_eq!(v["riskrt_approved"], false);
    assert_eq!(v["trading_authorized"], false);
    assert_eq!(v["submission_requests"], 0);
}

#[test]
fn replay_rejects_changed_terms_and_corrupt_identity() {
    let d = Run::new();
    let (a, b) = (frame(10000), frame(11000));
    let h = quote::reserve(&d.0, &a).unwrap();
    let mut other = a.clone();
    other.snapshot.version += 1;
    assert!(quote::recover(&d.0, &other, None).is_err());
    let alt = Run::new();
    let changed = quote::reserve(&alt.0, &other).unwrap();
    assert_ne!(h.approval_id, changed.approval_id);
    assert!(quote::consume(&d.0, &other, &b, &changed.approval_id).is_err());
    let path = d.0.join("btc-paper-hold.json");
    let data = fs::read_to_string(&path).unwrap();
    fs::write(path, data.replace(&h.approval_id, &changed.approval_id)).unwrap();
    assert!(quote::recover(&d.0, &a, None).is_err());
    assert!(quote::consume(&d.0, &a, &b, &h.approval_id).is_err());
    assert!(!d.0.join("btc-paper-use.json").exists());
}

#[test]
fn bad_refresh_cannot_write_a_use() {
    let d = Run::new();
    let a = frame(10000);
    let h = quote::reserve(&d.0, &a).unwrap();
    let mut duplicate = frame(11000);
    duplicate.sample.fixture = a.sample.fixture.clone();
    let mut cash = frame(11000);
    cash.snapshot.available_usd_cents += 1;
    cash.sample.balances[0].available = "40.41".into();
    let mut drift = frame(11000);
    drift.policy.max_gross_position_cents += 1;
    let mut inventory = frame(11000);
    inventory
        .snapshot
        .assets
        .get_mut(&Eth)
        .unwrap()
        .available_lots += 1;
    for b in [
        duplicate,
        cash,
        drift,
        inventory,
        frame(10500),
        frame(13995),
    ] {
        assert!(quote::consume(&d.0, &a, &b, &h.approval_id).is_err());
        assert_eq!(quote::recover(&d.0, &a, None).unwrap(), h);
    }
    assert!(
        quote::consume(&d.0, &a, &frame(13994), &h.approval_id)
            .unwrap()
            .journal
            .consumed
    );
}

#[test]
fn quote_and_portfolio_trials_cannot_cross_consume() {
    let d = Run::new();
    let e = Run::new();
    let (a, b) = (frame(10000), frame(11000));
    reserve(&d.0, &a).unwrap();
    let h = quote::reserve(&e.0, &a).unwrap();
    assert!(quote::consume(&d.0, &a, &b, &h.approval_id).is_err());
    assert!(consume(&e.0, &a, &b).is_err());
    assert!(!d.0.join("btc-paper-use.json").exists());
    assert!(!e.0.join("btc-paper-use.json").exists());
}

#[test]
fn only_one_paper_quote_consumer_wins() {
    let d = Run::new();
    let (a, b) = (frame(10000), frame(11000));
    let h = quote::reserve(&d.0, &a).unwrap();
    std::thread::scope(|s| {
        let run = || quote::consume(&d.0, &a, &b, &h.approval_id).is_ok();
        let x = s.spawn(run);
        let y = s.spawn(run);
        assert_ne!(x.join().unwrap(), y.join().unwrap());
    });
    assert!(quote::recover(&d.0, &a, Some(&b)).unwrap().journal.consumed);
}

#[cfg(unix)]
#[path = "market_binding/cash.rs"]
mod cash_tests;

#[cfg(unix)]
#[path = "market_binding/dispatch.rs"]
mod dispatch_tests;
