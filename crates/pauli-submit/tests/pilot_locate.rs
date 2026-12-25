#[path = "../examples/pilot_locate_support/lookup.rs"]
mod lookup;

#[allow(dead_code)]
#[path = "support/pilot_budget.rs"]
mod support;

use lookup::locate;

use pauli_submit::approval::ApprovedPlan;
use pauli_submit::guard::claim_once;
use pauli_submit::plan::PlanMode;

use support::{Scratch, approve, draft, fixture};

fn setup() -> (Scratch, ApprovedPlan) {
    let s = Scratch::new();

    s.create_state_directories();

    let plan = draft(&s, PlanMode::SupervisedLive, 2_000, &fixture());

    let approved = approve(plan, "2.02", 2_000);

    approved.save_new(s.0.join("approved.json")).unwrap();

    (s, approved)
}

#[test]
fn expired_claim_can_be_found_without_changing_it() {
    let (s, approved) = setup();

    let permit = claim_once(s.claims(), approved, 2_100).unwrap();

    let path = permit.attempt_path().to_owned();

    drop(permit);

    let old = std::fs::read(&path).unwrap();

    let approval = s.0.join("approved.json");

    let result = locate(&approval, &s.0).unwrap();

    assert_eq!(result["attempt"], serde_json::json!(path),);

    assert_eq!(result["state"], "ClaimOnly",);

    assert_eq!(result["trading_authorized"], false,);

    assert_eq!(result, locate(&approval, &s.0).unwrap(),);

    assert_eq!(old, std::fs::read(path).unwrap(),);
}

#[test]
fn same_digest_with_different_cap_is_refused() {
    let (s, approved) = setup();

    let other = approve(approved.plan().clone(), "3.00", 2_000);

    drop(claim_once(s.claims(), other, 2_100).unwrap());

    let error = locate(&s.0.join("approved.json"), &s.0).unwrap_err();
    assert_eq!(error.to_string(), "ambiguous or different saved approval");
}

#[test]
fn absent_claim_is_inconclusive() {
    let (s, _) = setup();

    let error = locate(&s.0.join("approved.json"), &s.0).unwrap_err();

    assert!(error.to_string().contains("cannot establish"),);
}
