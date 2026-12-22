#[allow(dead_code)]
#[path = "../examples/pilot_prompt/mod.rs"]
mod pilot_prompt;
#[allow(dead_code)]
#[path = "support/pilot_budget.rs"]
mod support;

use pauli_intent::budget::PilotBudget;
use pauli_submit::approval::ApprovedPlan;
use pauli_submit::pilot::PilotReview;
use pauli_submit::plan::PlanMode;
use pilot_prompt::{clock::remaining, exact, phrase};
use support::{Scratch, draft, fresh_fixture};

#[test]
fn exact_line_only() {
    for line in ["OK\n", "OK\r\n"] {
        assert_eq!(exact(line.as_bytes(), "OK").unwrap(), "OK");
    }
    for line in ["", "OK", " OK\n", "OK \n", "OK\r\r\n", "ok\n"] {
        assert!(exact(line.as_bytes(), "OK").is_err());
    }
    let long = "x".repeat(512);
    assert!(exact(format!("{long}\n").as_bytes(), &long).is_err());
}

#[test]
fn earlier_deadline_wins() {
    assert_eq!(remaining(100, 101, 105, 9, 130).unwrap(), 21);
    assert_eq!(remaining(100, 110, 129, 9, 130).unwrap(), 1);
    assert!(remaining(100, 110, 109, 15, 130).is_err());
    assert!(remaining(100, 110, 130, 15, 130).is_err());
    assert!(remaining(100, 110, 120, 30, 130).is_err());
    assert!(remaining(100, 100, 100, 0, 99).is_err());
}

#[test]
fn practice_cannot_authorize_live() {
    let s = Scratch::new();
    let now = 100_000;
    let mut data = fresh_fixture(now);
    let live = draft(&s, PlanMode::SupervisedLive, now, &data);
    let r = PilotReview::load(s.0.join("preview.json"), "BTC-USD", "25.00", now).unwrap();
    let cap = PilotBudget::from_usd("25.00").unwrap();
    let practice = phrase(&r, r.plan(), cap).unwrap();
    assert!(practice.starts_with("PRACTICE ONE ORDER "));
    assert_ne!(live.digest(), r.plan().digest());
    assert_eq!(
        phrase(&r, &live, cap).unwrap(),
        ApprovedPlan::budget_confirmation_text(&live, cap)
    );
    assert!(ApprovedPlan::approve_budgeted(live.clone(), "test", cap, &practice, now).is_err());
    assert!(phrase(&r, &live, PilotBudget::from_usd("24.99").unwrap()).is_err());
    data["preview"]["preview_id"] = "different".into();
    let replaced = draft(&s, PlanMode::SupervisedLive, now, &data);
    assert!(phrase(&r, &replaced, cap).is_err());
}
