use std::error::Error;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use pauli_submit::account_lock::PortfolioLease;
use pauli_submit::admission::inspect_portfolio;
use pauli_submit::approval::ApprovedPlan;
use pauli_submit::inspection::inspect_attempt;
use pauli_submit::plan::PlanMode;

use serde_json::{Value, json};

fn read(path: &Path) -> Result<Value, Box<dyn Error>> {
    if !path.symlink_metadata()?.is_file() {
        return Err("regular evidence file required".into());
    }

    let mut bytes = Vec::new();

    File::open(path)?.take(1_048_577).read_to_end(&mut bytes)?;

    if bytes.len() > 1_048_576 {
        return Err("oversized evidence".into());
    }

    Ok(serde_json::from_slice(&bytes)?)
}

pub fn locate(approval: &Path, state: &Path) -> Result<Value, Box<dyn Error>> {
    let raw = read(approval)?;

    let saved: ApprovedPlan = serde_json::from_value(raw.clone())?;

    let plan = saved.plan();

    if plan.mode() != PlanMode::SupervisedLive || saved.cash_budget_cents().is_none() {
        return Err("expected a budget-bound supervised approval".into());
    }

    saved.validate(
        raw["approved_at_ms"]
            .as_u64()
            .ok_or("missing approval time")?,
    )?;

    let claims = state.join("claims");

    let locks = state.join("locks");

    for dir in [&claims, &locks] {
        if !dir.is_dir() || dir.canonicalize()? != *dir {
            return Err("original canonical live state required".into());
        }
    }

    let lease = PortfolioLease::acquire(&locks, plan.portfolio_id())?;

    let report = inspect_portfolio(&claims, &lease, PlanMode::SupervisedLive)?;

    let mut matches = report
        .attempts
        .iter()
        .filter(|a| a.client_order_id == plan.client_order_id());

    let a = matches
        .next()
        .ok_or("claim not found. This cannot establish non-submission")?;

    if matches.next().is_some()
        || a.plan_digest != plan.digest()
        || read(&a.path)?["approved_plan"] != raw
    {
        return Err("ambiguous or different saved approval".into());
    }

    let inspected = inspect_attempt(&a.path)?;

    saved.validate(inspected.claimed_at_ms)?;

    if inspected.plan_digest != plan.digest() || inspected.state != a.state {
        return Err("claim changed during lookup".into());
    }

    Ok(json!({
        "version": 1,
        "attempt": a.path,
        "client_order_id": a.client_order_id,
        "plan_digest": a.plan_digest,
        "state": a.state,
        "admission": a.admission,
        "send_marker_present": inspected.started_at_ms.is_some(),
        "trading_authorized": false,
        "submission_requests": 0,
        "cancellation_requests": 0
    }))
}
