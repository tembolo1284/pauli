//! Offline fixture only. No credentials or live transport.
#[path = "support/ioc_fixture.rs"]
mod fixture;

use pauli_riskrt_demo::ioc_binding::{
    IOC_FIXTURE_PORTFOLIO, reserve,
    simulation::{FixtureAdmission, FixtureExecution, Scenario, StopAfter},
};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_pauli::durable::DurableReviewer;
use std::{error::Error, fs, path::Path};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [action, root, scenario, budget, bps, ceiling] = args.as_slice() else {
        return Err(
            "usage: reserve|execute|marker|report|recover ROOT full|partial|zero USD BPS CEILING"
                .into(),
        );
    };
    let scenario = match scenario.as_str() {
        "full" => Scenario::Full,
        "partial" => Scenario::Partial,
        "zero" => Scenario::Zero,
        _ => return Err("unknown scenario".into()),
    };
    let root = Path::new(root);
    let p = fixture::proposal(budget, bps.parse()?, ceiling)?;
    let (policy, snapshot) = fixture::risk();
    let journal = root.join("fictional-ioc-simulation.riskj");
    let locks = root.join("fictional-locks");
    let report = if action == "reserve" {
        fs::create_dir(root)?;
        fs::create_dir(&locks)?;
        let lease = PortfolioLease::acquire(&locks, IOC_FIXTURE_PORTFOLIO)?;
        let mut reviewer = DurableReviewer::create(&journal, IOC_FIXTURE_PORTFOLIO, 16)?;
        reserve(&p, &mut reviewer, &lease, &policy, &snapshot, fixture::NOW)?
    } else {
        let lease = PortfolioLease::acquire(&locks, IOC_FIXTURE_PORTFOLIO)?;
        let mut reviewer = DurableReviewer::recover(&journal, IOC_FIXTURE_PORTFOLIO)?;
        let directory = root.join("fictional-execution");
        let execution = FixtureExecution {
            directory: &directory,
            proposal: &p,
            scenario,
        };
        match action.as_str() {
            "recover" => execution.recover(&reviewer, &lease)?,
            "execute" | "marker" | "report" => {
                let stop = match action.as_str() {
                    "marker" => StopAfter::Marker,
                    "report" => StopAfter::Report,
                    _ => StopAfter::Complete,
                };
                execution.execute(
                    &mut reviewer,
                    &lease,
                    FixtureAdmission {
                        policy: &policy,
                        risk_snapshot: &snapshot,
                        fresh: &fixture::fresh(),
                        now_ms: fixture::FRESH_NOW,
                    },
                    stop,
                )?
            }
            _ => return Err("unknown offline action".into()),
        }
    };
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
