//! Recover uncertain submission identity; never submit or cancel an order.
//! verify ATTEMPT_FILE LOCK_DIR
//! capture-live ATTEMPT_FILE LOCK_DIR ENV_FILE (live-trading feature)

use std::error::Error;

use pauli_submit::account_lock::PortfolioLease;
use pauli_submit::inspection::inspect_attempt;
use pauli_submit::resolution::{recover_resolution, resolution_path};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();

    let command = match args.as_slice() {
        [command, _, _] if command == "verify" => command,

        [command, _, _, _] if command == "capture-live" => command,

        _ => {
            return Err("expected verify ATTEMPT_FILE LOCK_DIR \
                 or capture-live ATTEMPT_FILE LOCK_DIR ENV_FILE"
                .into());
        }
    };

    let attempt = &args[1];

    let inspection = inspect_attempt(attempt)?;

    let lease = PortfolioLease::acquire(&args[2], &inspection.portfolio_id)?;

    let identity = match command.as_str() {
        "verify" => recover_resolution(attempt, &lease)?,

        #[cfg(feature = "live-trading")]
        "capture-live" => {
            pauli_submit::resolution::record_live_resolution(attempt, &lease, &args[3])?
        }

        #[cfg(not(feature = "live-trading"))]
        "capture-live" => {
            return Err("capture-live requires --features live-trading".into());
        }

        _ => unreachable!(),
    };

    println!("{}", serde_json::to_string_pretty(&identity)?);

    println!("Resolution record: {}", resolution_path(attempt).display());

    println!("Identity recovered. No fill or terminal completion inferred.");

    println!("No order creation or cancellation request made.");

    Ok(())
}
