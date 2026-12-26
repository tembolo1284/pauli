//! Synthetic reserve/consume/inspect across independent process invocations.
//! Never use a production root. No authenticated example or transport is used.

#[path = "support/ioc_fixture.rs"]
mod fixture;

use std::error::Error;
use std::fs;
use std::path::Path;

use pauli_riskrt_demo::ioc_binding::{IOC_FIXTURE_PORTFOLIO, consume, inspect, reserve};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_pauli::durable::DurableReviewer;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [action, root_arg, budget, slippage, ceiling] = args.as_slice() else {
        return Err(
            "usage: reserve|consume|inspect SYNTHETIC_ROOT USD SLIPPAGE_BPS CEILING".into(),
        );
    };
    let root = Path::new(root_arg);
    let proposal = fixture::proposal(budget, slippage.parse()?, ceiling)?;
    let (policy, snapshot) = fixture::risk();
    let journal = root.join("fictional-ioc-policy.riskj");
    let locks = root.join("fictional-locks");
    let receipt = match action.as_str() {
        "reserve" => {
            fs::create_dir(root)?;
            fs::create_dir(&locks)?;
            let lease = PortfolioLease::acquire(&locks, IOC_FIXTURE_PORTFOLIO)?;
            let mut reviewer = DurableReviewer::create(&journal, IOC_FIXTURE_PORTFOLIO, 32)?;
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
            let lease = PortfolioLease::acquire(&locks, IOC_FIXTURE_PORTFOLIO)?;
            let mut reviewer = DurableReviewer::recover(&journal, IOC_FIXTURE_PORTFOLIO)?;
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
            let lease = PortfolioLease::acquire(&locks, IOC_FIXTURE_PORTFOLIO)?;
            let reviewer = DurableReviewer::recover(&journal, IOC_FIXTURE_PORTFOLIO)?;
            inspect(&proposal, &reviewer, &lease)?
        }
        _ => return Err("unknown offline action".into()),
    };
    println!("{}", serde_json::to_string_pretty(&receipt)?);
    Ok(())
}
