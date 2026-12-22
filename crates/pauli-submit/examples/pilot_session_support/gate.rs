use super::{Result, amount::atoms, audit::Snapshot, files, proof};
use pauli_submit::approval::ApprovedPlan;
use pauli_submit::pilot::PilotReview;
use pauli_submit::plan::{PlanDraft, PlanMode};
use serde_json::Value;
use std::path::Path;

pub fn baseline(dir: &Path, review: &PilotReview, start: u64) -> Result<Snapshot> {
    let b: Snapshot = serde_json::from_value(files::load(dir, "before.json")?)?;
    let key = proof::binding(review.plan(), "view-only")?;
    b.check(&key, "before")?;
    if b.start_ms < key["preview_ms"].as_u64().ok_or("missing preview time")?
        || b.end_ms > start
        || start - b.end_ms > 15_000
        || atoms(&b.usd.held)? != 0
        || atoms(&b.btc.held)? != 0
    {
        return Err("stale, misordered or encumbered wallet baseline".into());
    }
    review.retained_cost().check_available(&b.usd.available)?;
    Ok(b)
}

pub fn unchanged(old: &Snapshot, new: &Snapshot) -> Result<()> {
    new.check(&old.binding, "preflight")?;
    if new.start_ms < old.end_ms {
        return Err("wallet time reversal".into());
    }
    for (a, b) in [(&old.usd, &new.usd), (&old.btc, &new.btc)] {
        if a.account_hash != b.account_hash || a.total()? != b.total()? || atoms(&b.held)? != 0 {
            return Err("wallet balance, hold or account changed".into());
        }
    }
    Ok(())
}

pub fn rehearsal(
    r: &PilotReview,
    b: &Snapshot,
    report: &Value,
    start: u64,
    end: u64,
) -> Result<()> {
    let checked = report["checked_at_ms"]
        .as_u64()
        .ok_or("missing rehearsal time")?;
    if !(start..=end).contains(&checked)
        || report["mode"] != "coinbase-read-only-rehearsal"
        || report["product_id"] != "BTC-USD"
        || report["client_order_id"] != r.plan().client_order_id()
        || report["view_only"] != true
        || report["local_admission_clear"] != true
        || report["no_open_orders_observed"] != true
        || report["order_claim_created"] != false
        || report["submission_requests"] != 0
        || report["cancellation_requests"] != 0
        || report["cost"]["budget_cents"] != 2500
        || report["cost"]["limit_notional"] != r.retained_cost().limit_notional
        || atoms(report["available_usd"].as_str().ok_or("missing USD")?)?
            != atoms(&b.usd.available)?
    {
        return Err("funded rehearsal does not match this run".into());
    }
    Ok(())
}

pub fn approved(dir: &Path, decision: &Value, now: u64) -> Result<(ApprovedPlan, Snapshot)> {
    let approval: ApprovedPlan = serde_json::from_value(decision["approval"].clone())?;
    approval.validate(now)?;
    let raw = &decision["approval"];
    let start = raw["plan"]["created_at_ms"]
        .as_u64()
        .ok_or("missing creation time")?;
    let end = raw["approved_at_ms"]
        .as_u64()
        .ok_or("missing approval time")?;
    let opened = files::load(dir, "opened.json")?;
    if opened["action"] != "authorize-only" || opened["start_ms"] != start {
        return Err("run was not opened for this approval".into());
    }
    for name in ["approved.json", "attempt.json", "practice.json"] {
        match dir.join(name).symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            _ => return Err("occupied session. Inspect state and never resend".into()),
        }
    }
    let path = dir.join("preview.json");
    if !path.symlink_metadata()?.is_file() {
        return Err("regular preview required".into());
    }
    let review = PilotReview::load(&path, "BTC-USD", "25.00", start)?;
    let b = baseline(dir, &review, start)?;
    let draft =
        PlanDraft::from_preview_evidence(&path, PlanMode::SupervisedLive, start, 60_000, 30_000)?;
    if decision["mode"] != "authorize-only"
        || approval.cash_budget_cents() != Some(2500)
        || approval.plan().mode() != PlanMode::SupervisedLive
        || approval.plan().digest() != draft.digest()
        || proof::binding(&draft, "view-only")? != b.binding
        || decision["review_digest"] != review.plan().digest()
        || decision["baseline"] != serde_json::to_value(&b)?
        || decision["run"] != dir.file_name().and_then(|n| n.to_str()).ok_or("bad run")?
    {
        return Err("approval, baseline or preview mismatch".into());
    }
    rehearsal(&review, &b, &decision["rehearsal"], start, end)?;
    Ok((approval, b))
}
