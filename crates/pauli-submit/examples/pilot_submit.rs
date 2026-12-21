//! Explicit submission of a budget-bound approved pilot.
//!
//! WARNING: the live-trading build can place a real order.
//!
//! Requires:
//! --send-budgeted-approved-plan
//!     ENV_FILE APPROVAL_FILE CLAIM_DIR LOCK_DIR

#[cfg(feature = "live-trading")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::io::{self, Write};

    use pauli_coinbase::submission::SubmissionOutcome;
    use pauli_submit::approval::ApprovedPlan;
    use pauli_submit::execution::ExecutionDisposition;
    use pauli_submit::live::execute_budgeted_live_once;
    use pauli_submit::now_millis;
    use pauli_submit::plan::PlanMode;

    let arguments: Vec<String> = std::env::args().skip(1).collect();

    let [mode, env, approval, claims, locks] = arguments.as_slice() else {
        return Err(concat!(
            "expected --send-budgeted-approved-plan ",
            "ENV_FILE APPROVAL_FILE CLAIM_DIR LOCK_DIR"
        )
        .into());
    };

    if mode != "--send-budgeted-approved-plan" {
        return Err("explicit budgeted submission command required".into());
    }

    let approved = ApprovedPlan::load(approval, now_millis()?)?;

    if approved.plan().mode() != PlanMode::SupervisedLive {
        return Err("only SupervisedLive approvals may be submitted".into());
    }

    let cost = approved
        .budgeted_retained_cost()?
        .ok_or("approval lacks an explicit cash cap")?;

    println!("SUPERVISED BUDGETED LIVE SUBMISSION");

    println!("Client order ID: {}", approved.plan().client_order_id(),);

    println!("Product: {}", approved.plan().product_id(),);

    println!(
        "Modeled cash cap: {}.{:02} USD",
        cost.budget_cents / 100,
        cost.budget_cents % 100,
    );

    println!("Claim directory: {claims}");

    println!(
        "Exact payload:\n{}",
        serde_json::to_string_pretty(approved.plan().payload(),)?,
    );

    io::stdout().flush()?;

    let receipt = execute_budgeted_live_once(approved, env, claims, locks)?;

    println!("Disposition: {:?}", receipt.disposition);

    match &receipt.outcome_record {
        Ok(path) => {
            println!("Outcome saved: {}", path.display(),);

            if let Some(name) = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_suffix(".outcome.json"))
            {
                let claim = path.with_file_name(format!("{name}.json"));

                println!("Original attempt claim: {}", claim.display(),);
            }
        }

        Err(error) => {
            eprintln!("Outcome persistence failed: {error}");
        }
    }

    if receipt.outcome_record.is_err() {
        return Err("preserve the observed response and reconcile; do not resend".into());
    }

    match receipt.disposition {
        ExecutionDisposition::Attempted(SubmissionOutcome::Accepted(order)) => {
            println!("Coinbase order ID: {}", order.venue_order_id,);

            println!("Accepted is not filled; monitor the saved attempt.");

            Ok(())
        }

        ExecutionDisposition::Attempted(_) => {
            Err("submission requires review or reconciliation; do not resend".into())
        }

        ExecutionDisposition::NotSentThisRun { reason } => {
            Err(format!("not sent by this run: {reason}; inspect durable state").into())
        }
    }
}

#[cfg(not(feature = "live-trading"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    Err("pilot_submit requires the live-trading feature".into())
}
