//! Fresh-process fixture demonstration. No credentials or venue transport.
#[path = "support/eth_fixture.rs"]
mod f;

use pauli_riskrt_demo::eth_binding::{
    ETH_FIXTURE_PORTFOLIO, FreshEvidence, reserve,
    simulation::{FixtureAdmission, FixtureExecution, Scenario, StopAfter},
};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_pauli::durable::DurableReviewer;
use std::{error::Error, fs, path::Path};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [action, root, kind, scenario] = args.as_slice() else {
        return Err("usage: reserve|execute|claimed|consumed|marker|report|recover NEW_FIXTURE_ROOT passive-buy|ioc-buy|passive-sell|ioc-sell full|partial|zero".into());
    };
    let scenario = match scenario.as_str() {
        "full" => Scenario::Full,
        "partial" => Scenario::Partial,
        "zero" => Scenario::Zero,
        _ => return Err("unknown ETH fixture scenario".into()),
    };
    let p = f::propose(
        "eth-simulation",
        &f::market(f::NOW),
        &f::inventory(f::NOW),
        f::controls(kind)?,
    )?;
    let (policy, snapshot) = f::risk();
    let root = Path::new(root);
    let journal = root.join("fictional-eth.riskj");
    let locks = root.join("fixture-locks");
    let receipt = if action == "reserve" {
        fs::create_dir(root)?;
        fs::create_dir(&locks)?;
        let lease = PortfolioLease::acquire(&locks, ETH_FIXTURE_PORTFOLIO)?;
        let mut r = DurableReviewer::create(&journal, ETH_FIXTURE_PORTFOLIO, 16)?;
        reserve(&p, &mut r, &lease, &policy, &snapshot, f::NOW)?
    } else {
        let lease = PortfolioLease::acquire(&locks, ETH_FIXTURE_PORTFOLIO)?;
        let mut r = DurableReviewer::recover(&journal, ETH_FIXTURE_PORTFOLIO)?;
        let execution = FixtureExecution {
            directory: &root.join("fictional-execution"),
            proposal: &p,
            scenario,
        };
        if action == "recover" {
            execution.recover(&r, &lease)?
        } else {
            let stop = match action.as_str() {
                "execute" => StopAfter::Complete,
                "claimed" => StopAfter::Claimed,
                "consumed" => StopAfter::Consumed,
                "marker" => StopAfter::Marker,
                "report" => StopAfter::Report,
                _ => return Err("unknown ETH fixture action".into()),
            };
            execution.execute(
                &mut r,
                &lease,
                FixtureAdmission {
                    policy: &policy,
                    risk_snapshot: &snapshot,
                    fresh: FreshEvidence {
                        market: &f::market(f::FRESH),
                        inventory: &f::inventory(f::FRESH),
                        now_ms: f::FRESH,
                    },
                },
                stop,
            )?
        }
    };
    println!("{}", serde_json::to_string_pretty(&receipt)?);
    Ok(())
}
