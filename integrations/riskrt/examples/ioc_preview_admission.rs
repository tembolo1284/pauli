//! Offline-only preview-bound IOC admission demo. No venue clients.
#[path = "support/ioc_admission_fixture.rs"]
mod fixture;

use pauli_intent::ioc_preview as preview;
use pauli_riskrt_demo::ioc_binding::{
    IOC_FIXTURE_PORTFOLIO,
    admission::{Observation, PreviewAdmission},
    simulation::{Scenario, StopAfter},
};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_pauli::durable::DurableReviewer;
use std::{error::Error, fs, path::Path};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [action, root, digest, scenario, budget, bps, ceiling] = args.as_slice() else {
        return Err("usage: capture|reserve|execute|marker|report|recover ROOT DIGEST full|partial|zero USD BPS CEILING".into());
    };
    let root = Path::new(root);
    let path = root.join("diagnostic.json");
    let controls = fixture::controls(budget, bps.parse()?, ceiling);
    let scenario = match scenario.as_str() {
        "full" => Scenario::Full,
        "partial" => Scenario::Partial,
        "zero" => Scenario::Zero,
        _ => return Err("unknown fixture scenario".into()),
    };
    if action == "capture" {
        if digest != "-" {
            return Err("capture requires '-' as unused digest".into());
        }
        fs::create_dir(root)?;
        println!("{}", preview::save(&path, &fixture::capture(controls)?)?);
        return Ok(());
    }
    let a = PreviewAdmission::load(&path, digest, &controls)?;
    let (policy, snapshot) = fixture::risk();
    let locks = root.join("locks");
    let journal = root.join("fixture.riskj");
    let directory = root.join("execution");
    let result = if action == "reserve" {
        fs::create_dir(&locks)?;
        let lease = PortfolioLease::acquire(&locks, IOC_FIXTURE_PORTFOLIO)?;
        let mut r = DurableReviewer::create(&journal, IOC_FIXTURE_PORTFOLIO, 16)?;
        a.reserve(&mut r, &lease, &policy, &snapshot, fixture::RESERVE_MS)?
    } else {
        let lease = PortfolioLease::acquire(&locks, IOC_FIXTURE_PORTFOLIO)?;
        let mut r = DurableReviewer::recover(&journal, IOC_FIXTURE_PORTFOLIO)?;
        let (context, market) = fixture::fresh(&fixture::capture(controls)?);
        // Deterministic reconstruction of explicitly fictional retained inputs.
        let observation = Observation {
            context: &context,
            market: &market,
            policy: &policy,
            risk_snapshot: &snapshot,
            now_ms: fixture::EXECUTE_MS,
        };
        match action.as_str() {
            "recover" => a.recover(&directory, scenario, &r, &lease, observation)?,
            "execute" | "marker" | "report" => {
                let stop = match action.as_str() {
                    "marker" => StopAfter::Marker,
                    "report" => StopAfter::Report,
                    _ => StopAfter::Complete,
                };
                a.execute(&directory, scenario, &mut r, &lease, observation, stop)?
            }
            _ => return Err("unknown offline action".into()),
        }
    };
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}
