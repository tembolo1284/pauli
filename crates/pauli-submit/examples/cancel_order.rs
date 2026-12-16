//! CAN SEND A REAL CANCELLATION REQUEST.
//!
//! Usage: cancel_order --cancel-exact-saved-order ENV_FILE ATTEMPT_FILE LOCK_DIR OPERATOR

use std::error::Error;
use std::io::{self, IsTerminal, Write};

use pauli_submit::cancel::{CancelApproval, CancelOutcome, cancel_live_once};
use pauli_submit::monitor::{AcceptedClaim, monitor_live};
use pauli_submit::now_millis;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.len() != 5 || args[0] != "--cancel-exact-saved-order" {
        return Err(
            "requires --cancel-exact-saved-order ENV_FILE ATTEMPT_FILE LOCK_DIR OPERATOR".into(),
        );
    }

    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err("explicit interactive terminal confirmation is required".into());
    }

    let claim = AcceptedClaim::load(&args[2])?;
    let observation = monitor_live(&claim, &args[1])?;
    println!("Target: {claim:#?}");
    println!("Current observation: {observation:#?}");

    if !observation.can_cancel() {
        return Err("order is not currently observed as cancellable".into());
    }

    println!("This can cancel a real Coinbase order. Fills may race with cancellation.");
    println!("Enter the following exact confirmation:");
    println!("{}", claim.confirmation_text());
    print!("> ");
    io::stdout().flush()?;

    let mut confirmation = String::new();
    io::stdin().read_line(&mut confirmation)?;

    let approval =
        CancelApproval::approve(claim, &args[4], confirmation.trim_end(), now_millis()?)?;

    let receipt = cancel_live_once(approval, &args[1], &args[3])?;
    println!("Cancellation response: {:?}", receipt.outcome);

    match &receipt.outcome_record {
        Ok(path) => println!("Outcome saved: {}", path.display()),
        Err(error) => println!("Outcome persistence failed: {error}"),
    }

    println!("Monitor the saved order again to determine actual status.");
    println!("Do not repeat the cancellation request or remove the durable intent.");

    if receipt.outcome_record.is_err() {
        return Err("retain the response and reconcile; do not retry".into());
    }

    if receipt.outcome != CancelOutcome::Acknowledged {
        return Err("cancellation was not acknowledged; monitor and reconcile".into());
    }

    Ok(())
}
