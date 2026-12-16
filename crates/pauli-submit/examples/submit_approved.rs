//! Explicit live submission of an already-approved plan.
//!
//! THIS EXAMPLE CAN PLACE A REAL ORDER.
//!
//! Requires:
//! --send-exact-approved-plan ENV_FILE APPROVAL_FILE CLAIM_DIR LOCK_DIR

use std::error::Error;

use pauli_coinbase::submission::SubmissionOutcome;
use pauli_submit::approval::ApprovedPlan;
use pauli_submit::execution::ExecutionDisposition;
use pauli_submit::live::execute_live_once;
use pauli_submit::now_millis;

fn main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();

    if arguments.len() != 5 || arguments[0] != "--send-exact-approved-plan" {
        return Err("requires --send-exact-approved-plan \
             ENV_FILE APPROVAL_FILE CLAIM_DIR LOCK_DIR"
            .into());
    }

    let approved = ApprovedPlan::load(&arguments[2], now_millis()?)?;

    let receipt = execute_live_once(approved, &arguments[1], &arguments[3], &arguments[4])?;

    println!("Disposition: {:?}", receipt.disposition);

    match &receipt.outcome_record {
        Ok(path) => println!("Outcome saved: {}", path.display()),
        Err(error) => println!("Outcome persistence failed: {error}"),
    }

    if receipt.outcome_record.is_err() {
        return Err("retain the response and reconcile; do not resend".into());
    }

    match receipt.disposition {
        ExecutionDisposition::Attempted(SubmissionOutcome::Accepted(order)) => {
            println!("Coinbase order ID: {}", order.venue_order_id);
            println!("Accepted is not filled; monitor the destination order.");
            Ok(())
        }
        ExecutionDisposition::Attempted(_) => {
            Err("submission requires review or reconciliation; do not resend".into())
        }
        ExecutionDisposition::NotSentThisRun { reason } => {
            Err(format!("not sent by this run: {reason}").into())
        }
    }
}
