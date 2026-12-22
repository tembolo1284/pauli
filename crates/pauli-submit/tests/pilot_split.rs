#![cfg(feature = "live-trading")]
#[allow(dead_code)]
#[path = "../examples/pilot_session.rs"]
mod session;
#[allow(dead_code)]
#[path = "support/pilot_budget.rs"]
mod support;

use pauli_submit::{pilot::PilotReview, plan::PlanMode};
use serde_json::{Value, json};
use session::pilot_session_support::{Clock, files, split};
use std::{fs, path::Path, process::Command};
use support::{Scratch, fresh_fixture, write_evidence};

const FILE: &str = "practice-handoff.json";

fn fixture() -> (Scratch, Value) {
    let s = Scratch::new();
    let mut clock = Clock::begin().unwrap();
    let t = clock.start;
    let path = s.0.join("preview.json");
    write_evidence(&path, &fresh_fixture(t - 1000));
    let r = PilotReview::load(path, "BTC-USD", "25.00", t).unwrap();
    let p = r.plan();
    let before = json!({
        "binding":{"source":"view-only","portfolio":p.portfolio_id(),"client":p.client_order_id(),
            "product":"BTC-USD","cap_cents":2500,"preview_ms":t-1000,
            "preview_sha256":serde_json::to_value(p).unwrap()["evidence_sha256"]},
        "start_ms":t-900,"end_ms":t-800,"phase":"before",
        "usd":{"account_hash":"a".repeat(64),"available":"50","held":"0"},
        "btc":{"account_hash":"b".repeat(64),"available":"0.00010868","held":"0"}
    });
    files::save(&s.0, "before.json", &before).unwrap();
    files::save(
        &s.0,
        "opened.json",
        &json!({"action":"practice-start","start_ms":t}),
    )
    .unwrap();
    let record = json!({
        "run":s.0.file_name().unwrap().to_str().unwrap(),"mode":"practice-start",
        "baseline":before,"review_digest":p.digest(),"input_ms":0,"setup_ms":0,
        "rehearsal":{"checked_at_ms":t,"mode":"coinbase-read-only-rehearsal",
            "product_id":"BTC-USD","client_order_id":p.client_order_id(),
            "cost":r.retained_cost(),"available_usd":"50.00","view_only":true,
            "local_admission_clear":true,"no_open_orders_observed":true,
            "order_claim_created":false,"submission_requests":0,"cancellation_requests":0}
    });
    split::prepare(&s.0, record, &mut clock, p.expires_at_ms()).unwrap();
    let body = files::load(&s.0, FILE).unwrap();
    (s, body)
}

#[test]
fn split_restart() {
    if let Some(dir) = std::env::var_os("PAULI_SPLIT_TEST_DIR") {
        let dir = Path::new(&dir);
        let saved = files::load(dir, FILE).unwrap();
        let now = saved["ready_ms"].as_u64().unwrap() + 100;
        let (_, r, _, _) = split::resume(dir, now).unwrap();
        assert_eq!(r.plan().mode(), PlanMode::OfflineOnly);
        assert_eq!(r.plan().digest(), saved["review_digest"]);
        assert_eq!(
            r.plan().expires_at_ms(),
            saved["start_ms"].as_u64().unwrap() + 30_000
        );
        return;
    }
    let (s, body) = fixture();
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "split_restart"])
        .env("PAULI_SPLIT_TEST_DIR", &s.0)
        .output()
        .unwrap();
    assert!(child.status.success(), "{child:?}");
    let mark = files::load(&s.0, "practice-resume.json").unwrap();
    assert_eq!(mark["handoff_sha256"], files::hash(&body).unwrap());
    assert!(split::resume(&s.0, mark["resumed_ms"].as_u64().unwrap()).is_err());
    assert!(split::exclude_practice(&s.0).is_err());
    assert!(!s.claims().exists());
    assert!(!s.0.join("decision.json").exists());
}

#[test]
fn rejects_reversal_expiry_and_live_files() {
    let (s, b) = fixture();
    let ready = b["ready_ms"].as_u64().unwrap();
    assert!(split::resume(&s.0, ready - 1).is_err());
    assert!(split::resume(&s.0, b["deadline_ms"].as_u64().unwrap()).is_err());
    for name in [
        "decision.json",
        "approved.json",
        "attempt.json",
        "practice.json",
    ] {
        let file = s.0.join(name);
        fs::write(&file, b"occupied").unwrap();
        assert!(split::resume(&s.0, ready).is_err());
        fs::remove_file(file).unwrap();
    }
    assert!(!s.0.join("practice-resume.json").exists());
}

#[test]
fn rejects_corruption_rebound_evidence_and_extended_deadline() {
    let (s, b) = fixture();
    let now = b["ready_ms"].as_u64().unwrap();
    let path = s.0.join(FILE);
    fs::write(&path, br#"{"version":1,"body":{},"sha256":"bad"}"#).unwrap();
    assert!(split::resume(&s.0, now).is_err());
    for (field, bad) in [
        ("/mode", json!("authorize-only")),
        ("/input_ms", json!(60_000)),
        ("/run", json!("other")),
        ("/review_digest", json!("other")),
        ("/baseline/btc/available", json!("0")),
        ("/rehearsal/submission_requests", json!(1)),
        ("/deadline_ms", json!(now + 60_000)),
    ] {
        let mut changed = b.clone();
        *changed.pointer_mut(field).unwrap() = bad;
        fs::remove_file(&path).unwrap();
        files::save(&s.0, FILE, &changed).unwrap();
        assert!(split::resume(&s.0, now).is_err(), "{field}");
    }
    fs::remove_file(path).unwrap();
    files::save(&s.0, FILE, &b).unwrap();
    write_evidence(&s.0.join("preview.json"), &fresh_fixture(now - 1200));
    assert!(split::resume(&s.0, now).is_err());
    assert!(!s.0.join("practice-resume.json").exists());
}

#[test]
fn only_one_concurrent_resume_wins() {
    let (s, b) = fixture();
    let now = b["ready_ms"].as_u64().unwrap();
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        let attempt = || {
            barrier.wait();
            split::resume(&s.0, now).is_ok()
        };
        let other = scope.spawn(attempt);
        assert_ne!(attempt(), other.join().unwrap());
    });
}
