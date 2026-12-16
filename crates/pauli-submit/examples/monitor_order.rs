//! Read-only lookup of a persisted accepted order.
//!
//! Usage: monitor_order ENV_FILE ATTEMPT_FILE

use std::error::Error;

use pauli_submit::monitor::{AcceptedClaim, monitor_live};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.len() != 2 {
        return Err("requires ENV_FILE ATTEMPT_FILE".into());
    }

    let claim = AcceptedClaim::load(&args[1])?;
    let observation = monitor_live(&claim, &args[0])?;

    println!("Target: {claim:#?}");
    println!("Observation: {observation:#?}");
    println!("Cancellation eligible: {}", observation.can_cancel());
    println!(
        "Venue reports terminal status: {}",
        observation.is_terminal()
    );
    println!("Cumulative fills are not incremental executions; reconcile fills and fees.");

    Ok(())
}
