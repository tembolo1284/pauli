use super::Result;
use pauli_intent::budget::PilotBudget;
use pauli_submit::SubmitError;
use pauli_submit::approval::ApprovedPlan;
use pauli_submit::execution::Clock;
use pauli_submit::plan::{PlanDraft, PlanMode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

pub struct Time(pub u64);

impl Clock for Time {
    fn now_ms(&mut self) -> std::result::Result<u64, SubmitError> {
        self.0 += 100;
        Ok(self.0)
    }
}

pub fn prepare(root: &Path) -> Result<ApprovedPlan> {
    fs::create_dir(root.join("claims"))?;
    fs::create_dir(root.join("locks"))?;
    let mut r: Value = serde_json::from_str(include_str!("../../fixtures/preview-record.json"))?;
    r["instrument"]["price_ticks"] = json!(123750);
    r["order_payload"]["order_configuration"]["limit_limit_gtc"]["limit_price"] = json!("1237.50");
    r["book"]["bid_price"] = json!("1237.51");
    r["book"]["ask_price"] = json!("1237.52");
    r["preview"]["commission_total"] = json!("0.12375");
    r["preview"]["order_total"] = json!("24.87375");
    let hash = format!("{:x}", Sha256::digest(serde_json::to_vec(&r)?));
    let path = root.join("preview.json");
    fs::write(
        &path,
        serde_json::to_vec(&json!({"version":1,"record":r,"sha256":hash}))?,
    )?;
    let plan = PlanDraft::from_preview_evidence(path, PlanMode::OfflineOnly, 2000, 60000, 30000)?;
    let cap = PilotBudget::from_usd("25.00")?;
    let text = ApprovedPlan::budget_confirmation_text(&plan, cap);
    let approved = ApprovedPlan::approve_budgeted(plan, "offline-drill", cap, &text, 2100)?;
    let cost = approved.budgeted_retained_cost()?.ok_or("missing budget")?;
    assert_eq!(cost.reserved_cents, 2500);
    cost.check_available("25.00")?;
    approved.save_new(root.join("approved.json"))?;
    Ok(approved)
}

pub fn terminal() -> Value {
    let mut r: Value =
        serde_json::from_str(include_str!("../../fixtures/terminal-evidence.json")).unwrap();
    let order = &mut r["order"]["order"];
    order["order_configuration"]["limit_limit_gtc"]["limit_price"] = json!("1237.50");
    order["filled_value"] = json!("12.37495");
    r["pages"][0]["fills"][0]["price"] = json!("1237.49");
    r["pages"][1]["fills"][0]["price"] = json!("1237.50");
    r
}
