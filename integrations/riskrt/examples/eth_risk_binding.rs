//! Four synthetic ETH policies, no venue access or executable order.
#[path = "support/eth_fixture.rs"]
mod f;

use pauli_riskrt_demo::eth_binding::{
    ETH_FIXTURE_PORTFOLIO, FreshEvidence, consume, inspect, reserve,
};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_pauli::durable::DurableReviewer;
use std::{error::Error, fs, path::Path};

fn main() -> Result<(), Box<dyn Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let [action, root, kind] = args.as_slice() else {
        return Err("usage: reserve|consume|inspect NEW_SYNTHETIC_ROOT passive-buy|ioc-buy|passive-sell|ioc-sell".into());
    };
    let proposal = f::propose(
        "fixture-eth",
        &f::market(f::NOW),
        &f::inventory(f::NOW),
        f::controls(kind)?,
    )?;
    let (policy, snapshot) = f::risk();
    let root = Path::new(root);
    let journal = root.join("fictional-eth.riskj");
    let locks = root.join("fixture-locks");
    let receipt = match action.as_str() {
        "reserve" => {
            fs::create_dir(root)?;
            fs::create_dir(&locks)?;
            let lease = PortfolioLease::acquire(&locks, ETH_FIXTURE_PORTFOLIO)?;
            let mut reviewer = DurableReviewer::create(&journal, ETH_FIXTURE_PORTFOLIO, 16)?;
            reserve(&proposal, &mut reviewer, &lease, &policy, &snapshot, f::NOW)?
        }
        "consume" => {
            let lease = PortfolioLease::acquire(&locks, ETH_FIXTURE_PORTFOLIO)?;
            let mut reviewer = DurableReviewer::recover(&journal, ETH_FIXTURE_PORTFOLIO)?;
            consume(
                &proposal,
                &mut reviewer,
                &lease,
                &policy,
                &snapshot,
                FreshEvidence {
                    market: &f::market(f::FRESH),
                    inventory: &f::inventory(f::FRESH),
                    now_ms: f::FRESH,
                },
            )?
        }
        "inspect" => {
            let lease = PortfolioLease::acquire(&locks, ETH_FIXTURE_PORTFOLIO)?;
            inspect(
                &proposal,
                &DurableReviewer::recover(&journal, ETH_FIXTURE_PORTFOLIO)?,
                &lease,
            )?
        }
        _ => return Err("unknown ETH fixture action".into()),
    };
    println!("{}", serde_json::to_string_pretty(&receipt)?);
    Ok(())
}
