//! Offline portfolio admission diagnostics. Does not authorize or send an order.
//!
//! portfolio_status CLAIM_DIR LOCK_DIR PORTFOLIO_ID offline|live

use pauli_submit::account_lock::PortfolioLease;
use pauli_submit::admission::inspect_portfolio;
use pauli_submit::plan::PlanMode;
use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> =
        std::env::args().skip(1).collect();

    if args.len() != 4 {
        return Err(
            "expected CLAIM_DIR LOCK_DIR PORTFOLIO_ID offline|live"
                .into(),
        );
    }

    let mode = match args[3].as_str() {
        "offline" => PlanMode::OfflineOnly,

        "live" => PlanMode::SupervisedLive,

        _ => return Err("mode must be offline or live".into()),
    };

    let lease = PortfolioLease::acquire(
        &args[1],
        &args[2],
    )?;

    let report = inspect_portfolio(
        &args[0],
        &lease,
        mode,
    )?;

    println!(
        "{}",
        serde_json::to_string_pretty(&report)?
    );

    println!(
        "Local portfolio clear: {}",
        report.is_clear()
    );

    println!(
        "Offline diagnostic only; no venue checks or trading authorization."
    );

    if !report.is_clear() {
        return Err(
            "portfolio has unresolved local evidence".into(),
        );
    }

    Ok(())
}
