use super::{Case, Result, cancel, order, settle};
use pauli_submit::account_lock::PortfolioLease;
use pauli_submit::admission::{check_new_attempt, inspect_portfolio};
use pauli_submit::approval::ApprovedPlan;
use pauli_submit::guard::claim_once;
use pauli_submit::inspection::inspect_attempt;
use pauli_submit::monitor::AcceptedClaim;
use pauli_submit::plan::PlanMode;
use pauli_submit::resolution::{
    OfflineResolutionEvidence, OrderPage, record_offline_resolution, recover_offline_resolution,
};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn resolve(path: &Path, lease: &PortfolioLease, case: Case) -> Result<()> {
    let mut proof = OfflineResolutionEvidence {
        portfolio_id: lease.portfolio_id().to_owned(),
        started_at_ms: 120_000,
        finished_at_ms: 120_100,
        pages: vec![OrderPage {
            requested_cursor: None,
            response: json!({"has_next":false,"orders":[]}),
        }],
        lookup: order::terminal()["order"].take(),
    };
    assert!(record_offline_resolution(path, lease, &proof).is_err());
    assert!(AcceptedClaim::load(path).is_err());
    if case != Case::Marker {
        proof.pages[0].response["orders"] = json!([proof.lookup["order"]]);
        let id = record_offline_resolution(path, lease, &proof)?;
        assert_eq!(id.venue_order_id, "venue-order-1");
        assert_eq!(recover_offline_resolution(path, lease)?, id);
    }
    Ok(())
}

pub fn check(root: &Path, case: Case) -> Result<Value> {
    use Case::*;
    let claims = root.join("claims");
    let locks = root.join("locks");
    let a = ApprovedPlan::load(root.join("approved.json"), 2200)?;
    let plan = a.plan();
    assert_eq!(plan.mode(), PlanMode::OfflineOnly);
    assert_eq!(a.cash_budget_cents(), Some(2500));
    let lease = PortfolioLease::acquire(&locks, plan.portfolio_id())?;
    let report = inspect_portfolio(&claims, &lease, plan.mode())?;
    let [item] = report.attempts.as_slice() else {
        return Err("expected one claim".into());
    };
    let path = &item.path;
    assert_eq!(item.state, case.state());
    assert_eq!(item.plan_digest, plan.digest());
    assert_eq!(report.is_clear(), case == Complete);
    assert_eq!(
        inspect_attempt(path)?.started_at_ms.is_some(),
        case != Claim
    );
    assert!(check_new_attempt(&claims, &lease, &a).is_err());
    assert!(claim_once(&claims, a.clone(), 2600).is_err());

    let request = root.join("simulated-request.json");
    let sent = request.try_exists()?;
    assert_eq!(sent, !matches!(case, Claim | Marker));
    if sent {
        let payload: Value = serde_json::from_slice(&fs::read(request)?)?;
        assert_eq!(&payload, plan.payload());
    }
    let cancelled = root.join("simulated-cancel").try_exists()?;
    assert_eq!(cancelled, case.cancelled());
    assert_eq!(
        path.with_extension("cancel-intent.json").try_exists()?,
        cancelled
    );
    assert_eq!(
        path.with_extension("cancel-outcome.json").try_exists()?,
        matches!(case, Checkpoint | Complete)
    );
    if matches!(case, Marker | LostReply | Timeout) {
        resolve(path, &lease, case)?;
    }
    drop(lease);

    let completed = !matches!(case, Claim | Marker | Decline);
    if completed {
        let claim = AcceptedClaim::load(path)?;
        assert_eq!(claim.is_recovered(), matches!(case, LostReply | Timeout));
        if cancelled {
            cancel::reject_repeat(root, &claim);
        }
        if !matches!(case, Checkpoint | Complete) {
            settle::publish(&claim)?;
        }
        if case != Complete {
            settle::record(root, &claim)?;
        }
        settle::verify(&claim)?;
    } else {
        assert!(AcceptedClaim::load(path).is_err());
    }
    let lease = PortfolioLease::acquire(&locks, plan.portfolio_id())?;
    assert_eq!(inspect_attempt(path)?.state, case.state());
    assert_eq!(
        inspect_portfolio(&claims, &lease, plan.mode())?.is_clear(),
        completed
    );
    assert!(check_new_attempt(&claims, &lease, &a).is_err());
    Ok(json!({
        "case":case.name(), "state":item.state, "completed":completed,
        "plan_digest":plan.digest(), "simulated_submissions":u8::from(sent),
        "simulated_cancellations":u8::from(cancelled)
    }))
}
