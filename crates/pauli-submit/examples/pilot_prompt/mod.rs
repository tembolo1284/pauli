//! Shared terminal review. Only the live caller can persist an approval.
pub mod clock;

use clock::Clock;
use pauli_intent::budget::PilotBudget;
use pauli_submit::approval::ApprovedPlan;
use pauli_submit::pilot::PilotReview;
use pauli_submit::plan::{PlanDraft, PlanMode};
use std::io::{self, BufRead, IsTerminal, Write};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn exact(input: impl BufRead, required: &str) -> Result<String> {
    let mut line = String::new();
    input.take(513).read_line(&mut line)?;
    if line.len() > 512 || !line.ends_with('\n') {
        return Err("incomplete or oversized confirmation".into());
    }
    line.pop();
    if line.ends_with('\r') {
        line.pop();
    }
    if line != required {
        return Err("confirmation differs from the displayed line".into());
    }
    Ok(line)
}

pub fn phrase(review: &PilotReview, plan: &PlanDraft, budget: PilotBudget) -> Result<String> {
    let a = serde_json::to_value(review.plan())?;
    let b = serde_json::to_value(plan)?;
    if review.retained_cost().budget_cents != budget.cents()
        || a["evidence_sha256"] != b["evidence_sha256"]
        || a["evidence_record"] != b["evidence_record"]
        || review.plan().payload() != plan.payload()
        || review.plan().expires_at_ms() != plan.expires_at_ms()
    {
        return Err("review and proposed plan differ".into());
    }
    Ok(match plan.mode() {
        PlanMode::OfflineOnly => format!(
            "PRACTICE ONE ORDER {} WITH CASH CAP {} USD CENTS",
            plan.digest(),
            budget.cents()
        ),
        PlanMode::SupervisedLive => ApprovedPlan::budget_confirmation_text(plan, budget),
    })
}

pub fn recheck(
    file: impl AsRef<std::path::Path>,
    review: &PilotReview,
    usd: &str,
    start: u64,
) -> Result<()> {
    let plan = review.plan();
    if !file.as_ref().symlink_metadata()?.is_file()
        || PilotReview::load(file, plan.product_id(), usd, start)?
            .plan()
            .digest()
            != plan.digest()
    {
        return Err("preview changed during confirmation".into());
    }
    Ok(())
}

pub fn prompt(
    review: &PilotReview,
    plan: &PlanDraft,
    budget: PilotBudget,
    clock: &mut Clock,
    mut out: impl Write + IsTerminal,
) -> Result<(String, u64)> {
    let input = io::stdin();
    if !input.is_terminal() || !out.is_terminal() {
        return Err("interactive terminal required".into());
    }
    let expiry = plan.expires_at_ms();
    let (now, _, _) = clock.sample(expiry)?;
    review.validate(now)?;
    plan.validate(now)?;
    let required = phrase(review, plan, budget)?;
    match plan.mode() {
        PlanMode::OfflineOnly => writeln!(out, "PRACTICE ONLY. No live approval or order.")?,
        PlanMode::SupervisedLive => writeln!(out, "SUPERVISED LIVE PILOT AUTHORIZATION")?,
    }
    writeln!(out, "Product: {}", plan.product_id())?;
    writeln!(out, "Client order ID: {}", plan.client_order_id())?;
    writeln!(out, "Portfolio: {}", plan.portfolio_id())?;
    writeln!(
        out,
        "Modeled cash cap: {}.{:02} USD",
        budget.cents() / 100,
        budget.cents() % 100
    )?;
    writeln!(out, "Exact order payload: {:#}", plan.payload())?;
    writeln!(
        out,
        "Retained cost evidence: {}",
        serde_json::to_string_pretty(review.retained_cost())?
    )?;
    writeln!(out, "Fees are estimates. This step sends no order.")?;
    let (_, _, left) = clock.sample(expiry)?;
    writeln!(
        out,
        "Expiry: {expiry} Unix ms. Remaining at display: {left} ms."
    )?;
    write!(
        out,
        "Enter this exact line after review:\n{required}\nConfirmation: "
    )?;
    out.flush()?;
    let (_, before, _) = clock.sample(expiry)?;
    let line = exact(input.lock(), &required)?;
    let (_, after, _) = clock.sample(expiry)?;
    Ok((line, after - before))
}
