use super::{
    Result,
    audit::{Snapshot, compare},
    context::Context,
};
use pauli_submit::{
    completion::{completion_path, recover_completion},
    plan::{PlanDraft, PlanMode},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read, path::Path};

fn read(path: &Path) -> Result<Value> {
    if !path.symlink_metadata()?.is_file() {
        return Err("regular evidence required".into());
    }
    let mut data = Vec::new();
    File::open(path)?.take(1_048_577).read_to_end(&mut data)?;
    if data.len() > 1_048_576 {
        return Err("oversized evidence".into());
    }
    Ok(serde_json::from_slice(&data)?)
}

pub fn snapshot(file: &str) -> Result<Snapshot> {
    let raw = read(Path::new(file))?;
    let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&raw["body"])?));
    if raw["sha256"] != digest || raw["version"] != 1 {
        return Err("wallet checksum or version mismatch".into());
    }
    Ok(serde_json::from_value(raw["body"].clone())?)
}

pub fn binding(plan: &PlanDraft, source: &str) -> Result<Value> {
    let raw = serde_json::to_value(plan)?;
    Ok(json!({
        "source":source, "portfolio":plan.portfolio_id(), "client":plan.client_order_id(),
        "product":plan.product_id(), "cap_cents":2500,
        "preview_sha256":raw["evidence_sha256"], "preview_ms":raw["evidence_record"]["recorded_at_ms"]
    }))
}

pub fn reconcile(context: &Context, before: &Snapshot, after: Option<&Snapshot>) -> Result<Value> {
    let plan = context.approved.plan();
    let live = plan.mode() == PlanMode::SupervisedLive;
    if plan.product_id() != "BTC-USD"
        || plan.payload()["side"] != "BUY"
        || context.cash_budget_cents() != Some(2500)
    {
        return Err("expected a budgeted BTC-USD pilot buy".into());
    }
    let key = binding(plan, if live { "view-only" } else { "fixture" })?;
    before.check(&key, "before")?;
    context
        .approved
        .budgeted_retained_cost()?
        .ok_or("missing cash cap")?
        .check_available(&before.usd.available)?;
    let created = serde_json::to_value(plan)?["created_at_ms"]
        .as_u64()
        .ok_or("missing draft time")?;
    if before.start_ms < key["preview_ms"].as_u64().ok_or("missing preview time")?
        || before.end_ms > created
        || before.end_ms >= context.inspection.claimed_at_ms
    {
        return Err("baseline must follow preview and precede draft and claim".into());
    }
    let claim = context.accepted()?;
    let path = completion_path(&claim);
    let record = read(&path)?;
    let audit = recover_completion(&claim)?;
    if read(&path)? != record || !audit.terminal_ready {
        return Err("unstable completion".into());
    }
    let done = record["completed_at_ms"]
        .as_u64()
        .ok_or("missing completion time")?;
    let Some(after) = after else { return Ok(key) };
    after.check(&key, "after")?;
    if after.start_ms <= done {
        return Err("post-trade observation precedes completion".into());
    }
    let units = claim
        .historical_instrument()
        .ok_or("missing execution units")?;
    let result = compare(
        before,
        after,
        audit.recovered_filled_lots,
        &units.base_increment,
        &audit.recovered_value,
        &audit.recovered_commission,
    )?;
    Ok(json!({
        "version":1, "mode":plan.mode(), "plan_digest":plan.digest(),
        "client_order_id":claim.client_order_id(), "venue_order_id":claim.venue_order_id(),
        "completion_sha256":format!("{:x}", Sha256::digest(serde_json::to_vec(&record)?)),
        "venue_status":audit.venue_status, "fills":audit.unique_fills,
        "wallet":result, "trading_authorized":false,
        "submission_requests":0, "cancellation_requests":0
    }))
}
