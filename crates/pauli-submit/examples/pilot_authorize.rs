//! Explicit operator authorization of a budgeted pilot.
//!
//! pilot_authorize --authorize-budgeted
//!     EVIDENCE PRODUCT BUDGET_USD APPROVAL OPERATOR
//!
//! No order creation or cancellation calls are made.

use std::error::Error;
use std::io::{self, BufRead, IsTerminal, Read, Write};

use pauli_intent::budget::PilotBudget;
use pauli_submit::approval::ApprovedPlan;
use pauli_submit::now_millis;
use pauli_submit::pilot::PilotReview;
use pauli_submit::plan::{PlanDraft, PlanMode};

fn main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();

    let [mode, evidence, product, budget_text, output, operator] = arguments.as_slice() else {
        return Err(concat!(
            "expected --authorize-budgeted ",
            "EVIDENCE PRODUCT BUDGET_USD APPROVAL OPERATOR"
        )
        .into());
    };

    if mode != "--authorize-budgeted" {
        return Err("explicit --authorize-budgeted mode required".into());
    }

    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("live pilot approval requires an interactive terminal".into());
    }

    let budget = PilotBudget::from_usd(budget_text)?;

    let now = now_millis()?;

    // First obtain an OfflineOnly review.
    let review = PilotReview::load(evidence, product, budget_text, now)?;

    // Construct a separate live draft from the same evidence.
    let plan =
        PlanDraft::from_preview_evidence(evidence, PlanMode::SupervisedLive, now, 60_000, 30_000)?;

    // Reject any evidence replacement between the two reads.
    let reviewed = serde_json::to_value(review.plan())?;

    let proposed = serde_json::to_value(&plan)?;

    if reviewed["evidence_sha256"] != proposed["evidence_sha256"]
        || reviewed["evidence_record"] != proposed["evidence_record"]
        || review.plan().payload() != plan.payload()
    {
        return Err("preview evidence changed during authorization".into());
    }

    println!("SUPERVISED LIVE PILOT AUTHORIZATION");
    println!("Product: {}", plan.product_id());

    println!("Client order ID: {}", plan.client_order_id(),);

    println!("Portfolio: {}", plan.portfolio_id(),);

    println!(
        "Modeled cash cap: {}.{:02} USD",
        budget.cents() / 100,
        budget.cents() % 100,
    );

    println!("\nExact order payload:");

    println!("{}", serde_json::to_string_pretty(plan.payload(),)?,);

    println!("\nRetained cost evidence:");

    println!("{}", serde_json::to_string_pretty(review.retained_cost(),)?,);

    println!("Expires at Unix milliseconds: {}", plan.expires_at_ms(),);

    println!("\nFees remain estimates. This approval does not send an order.");

    let required = ApprovedPlan::budget_confirmation_text(&plan, budget);

    println!("\nType this exact confirmation:");
    println!("{required}");

    print!("Confirmation: ");
    io::stdout().flush()?;

    let stdin = io::stdin();

    let mut confirmation = String::new();

    stdin.lock().take(513).read_line(&mut confirmation)?;

    if confirmation.len() > 512 || !confirmation.ends_with('\n') {
        return Err("invalid or incomplete confirmation input".into());
    }

    let confirmation = confirmation.trim_end_matches(['\r', '\n']);

    let approved =
        ApprovedPlan::approve_budgeted(plan, operator, budget, confirmation, now_millis()?)?;

    approved.save_new(output)?;

    println!("\nBudget-bound approval saved: {output}");

    println!("Approval expires at: {}", approved.plan().expires_at_ms(),);

    println!("No order creation or cancellation request was made.");

    Ok(())
}
