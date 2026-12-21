#![cfg(feature = "live-trading")]

#[allow(dead_code)]
#[path = "support/pilot_budget.rs"]
mod support;

use std::fs;

use pauli_submit::approval::ApprovedPlan;
use pauli_submit::guard::claim_once;
use pauli_submit::live::execute_budgeted_live_once;
use pauli_submit::now_millis;
use pauli_submit::plan::PlanMode;
use serde_json::json;

use support::{Scratch, approve, draft, fixture, fresh_fixture};

#[test]
fn missing_cash_cap_blocks_pilot_entry() {
    let scratch = Scratch::new();
    let now = now_millis().unwrap();

    let plan = draft(&scratch, PlanMode::SupervisedLive, now, &fresh_fixture(now));

    let confirmation = plan.confirmation_text();

    let approved = ApprovedPlan::approve(plan, "fictional-operator", &confirmation, now).unwrap();

    let error = execute_budgeted_live_once(
        approved,
        scratch.0.join("missing.env"),
        scratch.claims(),
        scratch.locks(),
    )
    .unwrap_err();

    assert!(error.to_string().contains("explicit cash cap"), "{error}",);
}

#[test]
fn budgeted_offline_plan_cannot_reach_live_transport() {
    let scratch = Scratch::new();
    let now = now_millis().unwrap();

    let approved = approve(
        draft(&scratch, PlanMode::OfflineOnly, now, &fresh_fixture(now)),
        "2.02",
        now,
    );

    let error = execute_budgeted_live_once(
        approved,
        scratch.0.join("missing.env"),
        scratch.claims(),
        scratch.locks(),
    )
    .unwrap_err();

    assert!(error.to_string().contains("OfflineOnly"), "{error}",);
}

#[test]
fn expired_budgeted_live_approval_is_rejected() {
    let scratch = Scratch::new();

    let approved = approve(
        draft(&scratch, PlanMode::SupervisedLive, 2_000, &fixture()),
        "2.02",
        2_000,
    );

    let error = execute_budgeted_live_once(
        approved,
        scratch.0.join("missing.env"),
        scratch.claims(),
        scratch.locks(),
    )
    .unwrap_err();

    assert!(error.to_string().contains("not currently valid"), "{error}",);
}

#[test]
fn unresolved_attempt_blocks_budgeted_live_execution() {
    let scratch = Scratch::new();

    scratch.create_state_directories();

    let now = now_millis().unwrap();

    let previous = approve(
        draft(&scratch, PlanMode::SupervisedLive, now, &fresh_fixture(now)),
        "2.02",
        now,
    );

    drop(claim_once(scratch.claims(), previous, now).unwrap());

    let mut next_record = fresh_fixture(now);

    next_record["order_payload"]["client_order_id"] = json!("fictional-next-pilot-order");

    let next = approve(
        draft(&scratch, PlanMode::SupervisedLive, now, &next_record),
        "2.02",
        now,
    );

    let error = execute_budgeted_live_once(
        next,
        scratch.0.join("missing.env"),
        scratch.claims(),
        scratch.locks(),
    )
    .unwrap_err();

    assert!(
        error
            .to_string()
            .contains("another portfolio attempt blocks admission"),
        "{error}",
    );

    assert_eq!(fs::read_dir(scratch.claims()).unwrap().count(), 1,);
}

#[test]
fn missing_credentials_do_not_create_claim() {
    let scratch = Scratch::new();

    scratch.create_state_directories();

    let now = now_millis().unwrap();

    let approved = approve(
        draft(&scratch, PlanMode::SupervisedLive, now, &fresh_fixture(now)),
        "2.02",
        now,
    );

    let error = execute_budgeted_live_once(
        approved,
        scratch.0.join("missing.env"),
        scratch.claims(),
        scratch.locks(),
    )
    .unwrap_err();

    assert!(
        error.to_string().contains("cannot open credential file"),
        "{error}",
    );

    assert_eq!(fs::read_dir(scratch.claims()).unwrap().count(), 0,);
}
