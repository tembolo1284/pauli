//! Synthetic reserve/consume/inspect across independent process invocations.
//! Never use a production root. No authenticated example or transport is used.

#[path = "support/policy_fixture.rs"]
mod fixture;

use std::error::Error;
use std::fs;
use std::path::Path;

use pauli_riskrt_demo::policy_binding::{consume, inspect, reserve};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_pauli::durable::DurableReviewer;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [action, root_arg, budget, offset, ceiling] = args.as_slice() else {
        return Err("usage: reserve|consume|inspect SYNTHETIC_ROOT USD OFFSET_BPS CEILING".into());
    };
    let root = Path::new(root_arg);
    let proposal = fixture::proposal(budget, offset.parse()?, ceiling)?;
    let (policy, snapshot) = fixture::risk();
    let journal = root.join("fictional-passive-policy.riskj");
    let locks = root.join("fictional-locks");
    let receipt = match action.as_str() {
        "reserve" => {
            fs::create_dir(root)?;
            fs::create_dir(&locks)?;
            let lease = PortfolioLease::acquire(&locks, fixture::PORTFOLIO)?;
            let mut reviewer = DurableReviewer::create(&journal, fixture::PORTFOLIO, 32)?;
            reserve(
                &proposal,
                &mut reviewer,
                &lease,
                &policy,
                &snapshot,
                fixture::NOW,
            )?
        }
        "consume" => {
            let lease = PortfolioLease::acquire(&locks, fixture::PORTFOLIO)?;
            let mut reviewer = DurableReviewer::recover(&journal, fixture::PORTFOLIO)?;
            consume(
                &proposal,
                &mut reviewer,
                &lease,
                &policy,
                &snapshot,
                &fixture::fresh(),
                fixture::FRESH_NOW,
            )?
        }
        "inspect" => {
            let lease = PortfolioLease::acquire(&locks, fixture::PORTFOLIO)?;
            let reviewer = DurableReviewer::recover(&journal, fixture::PORTFOLIO)?;
            inspect(&proposal, &reviewer, &lease)?
        }
        _ => return Err("unknown offline action".into()),
    };
    println!("{}", serde_json::to_string_pretty(&receipt)?);
    Ok(())
}
