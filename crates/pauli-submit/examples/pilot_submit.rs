//! Explicit budget-bound live order submission. Never retry this command.

#[cfg(feature = "live-trading")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::io::{self, Write};
    use std::path::Path;

    use pauli_coinbase::submission::SubmissionOutcome;
    use pauli_submit::approval::ApprovedPlan;
    use pauli_submit::execution::ExecutionDisposition;
    use pauli_submit::live::{execute_budgeted_live_once_reporting, paths::pilot_paths};
    use pauli_submit::now_millis;
    use pauli_submit::plan::PlanMode;

    let args: Vec<_> = std::env::args().skip(1).collect();

    let [mode, env, approval, claims, locks] = args.as_slice() else {
        return Err(
            "expected --send-budgeted-approved-plan ENV_FILE APPROVAL_FILE CLAIM_DIR LOCK_DIR"
                .into(),
        );
    };

    if mode != "--send-budgeted-approved-plan" {
        return Err("explicit budgeted submission command required".into());
    }

    let (claims, locks) = pilot_paths(Path::new(claims), Path::new(locks))?;

    for file in [env, approval] {
        if !std::fs::symlink_metadata(file)?.is_file() {
            return Err("expected regular credential and approval files".into());
        }
    }

    let approved = ApprovedPlan::load(approval, now_millis()?)?;

    let plan = approved.plan();

    if plan.mode() != PlanMode::SupervisedLive {
        return Err("requires SupervisedLive approval".into());
    }

    let cost = approved
        .budgeted_retained_cost()?
        .ok_or("missing explicit cash cap")?;

    let mut out = io::stdout().lock();

    writeln!(out, "SUPERVISED BUDGETED LIVE SUBMISSION")?;

    writeln!(out, "Client order ID: {}", plan.client_order_id(),)?;

    writeln!(out, "Product: {}", plan.product_id(),)?;

    writeln!(out, "Plan digest: {}", plan.digest(),)?;

    writeln!(
        out,
        "Modeled cash cap: {}.{:02} USD",
        cost.budget_cents / 100,
        cost.budget_cents % 100
    )?;

    writeln!(out, "Claim directory: {}", claims.display(),)?;

    writeln!(out, "Exact payload: {:#}", plan.payload(),)?;

    out.flush()?;

    let receipt = execute_budgeted_live_once_reporting(approved, env, claims, locks, |path| {
        writeln!(out, "Original attempt claim: {}", path.display(),)?;

        out.flush()
    })?;

    if let Err(error) = &receipt.outcome_record {
        eprintln!(
            "Outcome persistence failed: {error}. Observed: {:?}",
            receipt.disposition
        );

        return Err("preserve the response and inspect the claim. Do not resend".into());
    }

    writeln!(out, "Disposition: {:?}", receipt.disposition,)?;

    writeln!(out, "Outcome saved: {}", receipt.outcome_record?.display(),)?;

    match receipt.disposition {
        ExecutionDisposition::Attempted(SubmissionOutcome::Accepted(order)) => {
            writeln!(out, "Coinbase order ID: {}", order.venue_order_id,)?;

            writeln!(
                out,
                "Monitor the saved attempt. Acceptance does not establish a fill."
            )?;

            Ok(())
        }

        ExecutionDisposition::Attempted(SubmissionOutcome::Uncertain(_)) => {
            Err("uncertain submission. Resolve the original client order ID. Do not resend".into())
        }

        ExecutionDisposition::Attempted(SubmissionOutcome::Declined(_)) => {
            Err("declined. Retain evidence and review. Do not resend".into())
        }

        ExecutionDisposition::NotSentThisRun { .. } => {
            Err("not sent by this run. Inspect the claim and send marker. Do not resend".into())
        }
    }
}

#[cfg(not(feature = "live-trading"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    Err("pilot_submit requires the live-trading feature".into())
}
