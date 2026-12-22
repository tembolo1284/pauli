#![cfg(feature = "live-trading")]

#[allow(dead_code)]
#[path = "support/pilot_budget.rs"]
mod support;

use pauli_submit::guard::claim_once;
use pauli_submit::live::timing::measure;
use pauli_submit::now_millis;
use pauli_submit::pilot::PilotReview;
use pauli_submit::plan::PlanMode;

use support::{Scratch, approve, draft, fresh_fixture, write_evidence};

fn review(s: &Scratch, now: u64) -> PilotReview {
    let path = s.0.join("review.json");

    write_evidence(&path, &fresh_fixture(now));

    PilotReview::load(path, "BTC-USD", "2.02", now).unwrap()
}

fn refusal(s: &Scratch, review: &PilotReview) -> String {
    measure(review, &s.0.join("absent.env"), &s.claims(), &s.locks())
        .unwrap_err()
        .to_string()
}

#[test]
fn expiry_precedes_access_to_state() {
    let s = Scratch::new();

    assert!(refusal(&s, &review(&s, 100_000),).contains("not currently valid"),);

    assert!(!s.locks().exists());
}

#[test]
fn existing_claim_stops_probe_before_credentials() {
    let s = Scratch::new();

    s.create_state_directories();

    let now = now_millis().unwrap();

    let plan = draft(&s, PlanMode::SupervisedLive, now, &fresh_fixture(now));

    drop(claim_once(s.claims(), approve(plan, "2.02", now), now).unwrap());

    assert!(refusal(&s, &review(&s, now),).contains("already been claimed"),);

    assert_eq!(std::fs::read_dir(s.claims()).unwrap().count(), 1,);
}

#[test]
fn missing_credentials_leave_no_claim() {
    let s = Scratch::new();

    s.create_state_directories();

    let error = refusal(&s, &review(&s, now_millis().unwrap()));

    assert!(error.contains("cannot open credential file"), "{error}",);

    assert_eq!(std::fs::read_dir(s.claims()).unwrap().count(), 0,);
}
