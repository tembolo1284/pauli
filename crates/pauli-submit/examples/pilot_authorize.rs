//! Local authorization only. No submission or cancellation.
mod pilot_prompt;

use pauli_intent::budget::PilotBudget;
use pauli_submit::approval::ApprovedPlan;
use pauli_submit::pilot::PilotReview;
use pauli_submit::plan::{PlanDraft, PlanMode};
use pilot_prompt::{Result, clock::Clock, prompt};
use std::io::{self, IsTerminal};

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [mode, evidence, product, usd, output, operator] = args.as_slice() else {
        return Err(
            "expected --authorize-budgeted EVIDENCE PRODUCT BUDGET_USD APPROVAL OPERATOR".into(),
        );
    };
    if mode != "--authorize-budgeted" || !std::fs::symlink_metadata(evidence)?.is_file() {
        return Err("explicit budgeted authorization and regular preview required".into());
    }
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("interactive terminal required".into());
    }
    let budget = PilotBudget::from_usd(usd)?;
    let mut clock = Clock::begin()?;
    let review = PilotReview::load(evidence, product, usd, clock.start)?;
    let plan = PlanDraft::from_preview_evidence(
        evidence,
        PlanMode::SupervisedLive,
        clock.start,
        60_000,
        30_000,
    )?;
    let (line, input_ms) = prompt(&review, &plan, budget, &mut clock, io::stdout().lock())?;
    pilot_prompt::recheck(evidence, &review, usd, clock.start)?;
    let expiry = plan.expires_at_ms();
    let (now, _, _) = clock.sample(expiry)?;
    let approved = ApprovedPlan::approve_budgeted(plan, operator, budget, &line, now)?;
    approved.validate(clock.sample(expiry)?.0)?;
    approved.save_new(output)?;
    println!("Budget-bound approval saved: {output}");
    println!("Approval expires at: {expiry}. Input took {input_ms} ms.");
    println!("No order creation or cancellation request was made.");
    let (_, _, left) = clock.sample(expiry)?;
    println!("Remaining at save: {left} ms.");
    Ok(())
}
