#![cfg(feature = "live-trading")]
#[allow(dead_code)]
#[path = "../examples/pilot_session.rs"]
mod session;
#[allow(dead_code)]
#[path = "support/pilot_budget.rs"]
mod support;

use pauli_submit::{pilot::PilotReview, plan::PlanMode};
use serde_json::{Value, json};
use session::pilot_session_support::{dispatch, files, gate};
use support::{Scratch, approve, draft, fresh_fixture};

fn fixture() -> (Scratch, Value) {
    let s = Scratch::new();
    let live = draft(&s, PlanMode::SupervisedLive, 2000, &fresh_fixture(1000));
    let review = PilotReview::load(s.0.join("preview.json"), "BTC-USD", "25.00", 2000).unwrap();
    assert_ne!(dispatch::line(&live), dispatch::line(review.plan()));
    assert!(dispatch::line(review.plan()).starts_with("PRACTICE SEND "));
    let plan = serde_json::to_value(&live).unwrap();
    let before = json!({
        "binding":{"source":"view-only","portfolio":live.portfolio_id(),"client":live.client_order_id(),
            "product":"BTC-USD","cap_cents":2500,"preview_sha256":plan["evidence_sha256"],"preview_ms":1000},
        "start_ms":1100,"end_ms":1200,"phase":"before",
        "usd":{"account_hash":"a".repeat(64),"available":"50","held":"0"},
        "btc":{"account_hash":"b".repeat(64),"available":"0.00010868","held":"0"}
    });
    files::save(&s.0, "before.json", &before).unwrap();
    files::save(
        &s.0,
        "opened.json",
        &json!({"action":"authorize-only","start_ms":2000}),
    )
    .unwrap();
    let record = json!({
        "run":s.0.file_name().unwrap().to_str().unwrap(), "mode":"authorize-only",
        "baseline":before, "review_digest":review.plan().digest(),
        "approval":approve(live,"25.00",3000),
        "rehearsal":{"checked_at_ms":2500,"mode":"coinbase-read-only-rehearsal",
            "product_id":"BTC-USD","client_order_id":review.plan().client_order_id(),
            "cost":review.retained_cost(),"available_usd":"50.00","view_only":true,
            "local_admission_clear":true,"no_open_orders_observed":true,
            "order_claim_created":false,"submission_requests":0,"cancellation_requests":0}
    });
    (s, record)
}

#[test]
fn replay_and_exclusive_handoff() {
    let (s, r) = fixture();
    files::save(&s.0, "decision.json", &r).unwrap();
    assert!(files::save(&s.0, "decision.json", &r).is_err());
    let saved = files::load(&s.0, "decision.json").unwrap();
    let (a, _) = gate::approved(&s.0, &saved, 3100).unwrap();
    assert!(gate::approved(&s.0, &saved, a.plan().expires_at_ms()).is_err());
    a.save_new(s.0.join("approved.json")).unwrap();
    assert!(gate::approved(&s.0, &saved, 3200).is_err());
    assert!(!s.claims().exists());
}

#[test]
fn rejects_mixed_evidence() {
    let (s, r) = fixture();
    for (field, bad) in [
        ("/mode", json!("practice")),
        ("/run", json!("other")),
        ("/review_digest", json!("different")),
        ("/baseline/btc/available", json!("0")),
        ("/approval/cash_budget_cents", json!(2499)),
        ("/rehearsal/checked_at_ms", json!(3100)),
        ("/rehearsal/no_open_orders_observed", json!(false)),
        ("/rehearsal/submission_requests", json!(1)),
    ] {
        let mut changed = r.clone();
        *changed.pointer_mut(field).unwrap() = bad;
        assert!(gate::approved(&s.0, &changed, 3300).is_err(), "{field}");
    }
    support::write_evidence(&s.0.join("preview.json"), &fresh_fixture(1001));
    assert!(gate::approved(&s.0, &r, 3300).is_err());
}

#[test]
fn detects_changes_from_nonzero_btc() {
    let (s, r) = fixture();
    let (_, b) = gate::approved(&s.0, &r, 3200).unwrap();
    let mut new = b.clone();
    new.phase = "preflight".into();
    new.start_ms = 3300;
    new.end_ms = 3400;
    gate::unchanged(&b, &new).unwrap();
    new.btc.available = "0.00010867".into();
    assert!(gate::unchanged(&b, &new).is_err());
    new.btc.held = "0.00000001".into();
    assert!(gate::unchanged(&b, &new).is_err());
}
