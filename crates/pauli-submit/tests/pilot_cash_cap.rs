#[allow(dead_code)]
#[path = "support/pilot_budget.rs"]
mod support;

use std::fs;

use pauli_intent::budget::PilotBudget;
use pauli_submit::approval::ApprovedPlan;
use pauli_submit::plan::{PlanDraft, PlanMode};
use serde_json::{Value, json};

use support::{Scratch, approve, draft, fixture, preview};

const NOW: u64 = 2_000;

fn plan(scratch: &Scratch) -> PlanDraft {
    draft(scratch, PlanMode::SupervisedLive, NOW, &fixture())
}

#[test]
fn budget_is_bound_to_confirmation() {
    let scratch = Scratch::new();
    let plan = plan(&scratch);

    let budget = PilotBudget::from_usd("2.02").unwrap();

    let confirmation = ApprovedPlan::budget_confirmation_text(&plan, budget);

    assert!(confirmation.contains(plan.digest()));

    assert!(confirmation.ends_with("WITH CASH CAP 202 USD CENTS"));
}

#[test]
fn legacy_confirmation_cannot_authorize_budget() {
    let scratch = Scratch::new();
    let plan = plan(&scratch);

    let confirmation = plan.confirmation_text();

    let budget = PilotBudget::from_usd("2.02").unwrap();

    assert!(
        ApprovedPlan::approve_budgeted(plan, "fictional-operator", budget, &confirmation, NOW,)
            .is_err()
    );
}

#[test]
fn budgeted_approval_round_trip() {
    let scratch = Scratch::new();

    let approved = approve(plan(&scratch), "2.02", NOW);

    let output = scratch.0.join("approved.json");

    approved.save_new(&output).unwrap();

    let recovered = ApprovedPlan::load(&output, NOW + 100).unwrap();

    assert_eq!(recovered.cash_budget_cents(), Some(202),);

    assert_eq!(recovered.plan().digest(), approved.plan().digest(),);

    assert_eq!(recovered.plan().mode(), PlanMode::SupervisedLive,);

    let cost = recovered.budgeted_retained_cost().unwrap().unwrap();

    assert_eq!(cost.reserved_cents, 202);
    assert_eq!(cost.limit_notional, "1.9998");
}

#[test]
fn legacy_approval_serialization_is_preserved() {
    let scratch = Scratch::new();
    let plan = plan(&scratch);

    let confirmation = plan.confirmation_text();

    let approved = ApprovedPlan::approve(plan, "legacy-operator", &confirmation, NOW).unwrap();

    let encoded = serde_json::to_value(&approved).unwrap();

    assert!(encoded.get("cash_budget_cents").is_none());

    let recovered: ApprovedPlan = serde_json::from_value(encoded).unwrap();

    recovered.validate(NOW + 100).unwrap();

    assert_eq!(recovered.cash_budget_cents(), None,);

    assert!(recovered.budgeted_retained_cost().unwrap().is_none());
}

#[test]
fn changing_cash_cap_invalidates_approval() {
    let scratch = Scratch::new();

    let approved = approve(plan(&scratch), "2.02", NOW);

    for changed in [201, 203, 2500, 2501] {
        let mut encoded = serde_json::to_value(&approved).unwrap();

        encoded["cash_budget_cents"] = json!(changed);

        let recovered: ApprovedPlan = serde_json::from_value(encoded).unwrap();

        assert!(
            recovered.validate(NOW).is_err(),
            "unexpectedly accepted cap: {changed}",
        );
    }
}

#[test]
fn stripping_cash_cap_invalidates_budget_confirmation() {
    let scratch = Scratch::new();

    let approved = approve(plan(&scratch), "2.02", NOW);

    let mut encoded = serde_json::to_value(&approved).unwrap();

    encoded.as_object_mut().unwrap().remove("cash_budget_cents");

    let recovered: ApprovedPlan = serde_json::from_value(encoded).unwrap();

    assert!(recovered.validate(NOW).is_err());
}

#[test]
fn insufficient_cash_cap_cannot_be_approved() {
    let scratch = Scratch::new();
    let plan = plan(&scratch);

    let budget = PilotBudget::from_usd("2.01").unwrap();

    let confirmation = ApprovedPlan::budget_confirmation_text(&plan, budget);

    assert!(
        ApprovedPlan::approve_budgeted(plan, "fictional-operator", budget, &confirmation, NOW,)
            .is_err()
    );
}

#[test]
fn fresh_preview_must_remain_inside_cash_cap() {
    let scratch = Scratch::new();

    let approved = approve(plan(&scratch), "2.02", NOW);

    let mut current = preview();

    assert!(approved.budgeted_preview_cost(&current).unwrap().is_some());

    current.order_total = Some("2.03".to_owned());

    assert!(approved.budgeted_preview_cost(&current).is_err());

    current = preview();

    current.commission_total = Some("0.02".to_owned());

    assert!(approved.budgeted_preview_cost(&current).is_err());
}

#[test]
fn cash_requirement_must_be_available() {
    let scratch = Scratch::new();

    let approved = approve(plan(&scratch), "2.02", NOW);

    let cost = approved.budgeted_preview_cost(&preview()).unwrap().unwrap();

    assert!(cost.check_available("2.02").is_ok());
    assert!(cost.check_available("2.0199").is_err());
    assert!(cost.check_available("0").is_err());
}

#[test]
fn malformed_preview_estimates_fail_closed() {
    let scratch = Scratch::new();

    let approved = approve(plan(&scratch), "2.02", NOW);

    for amount in ["", "NaN", "-1", "0", "1e3"] {
        let mut current = preview();

        current.order_total = Some(amount.to_owned());

        assert!(
            approved.budgeted_preview_cost(&current).is_err(),
            "unexpectedly accepted total: {amount}",
        );
    }
}

#[test]
fn expiration_is_not_extended_by_cash_cap() {
    let scratch = Scratch::new();

    let approved = approve(plan(&scratch), "2.02", NOW);

    assert!(approved.validate(approved.plan().expires_at_ms(),).is_err());
}

#[test]
fn tampered_saved_cash_cap_fails_loading() {
    let scratch = Scratch::new();

    let approved = approve(plan(&scratch), "2.02", NOW);

    let output = scratch.0.join("approved.json");

    approved.save_new(&output).unwrap();

    let mut saved: Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();

    saved["cash_budget_cents"] = json!(2500);

    fs::write(&output, serde_json::to_vec(&saved).unwrap()).unwrap();

    assert!(ApprovedPlan::load(&output, NOW + 100).is_err());
}
