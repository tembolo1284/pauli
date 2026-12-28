//! Offline-only preview-bound sell admission. No venue clients.
#[path = "support/sell_admission_fixture.rs"]
mod fixture;

use pauli_intent::sell_preview::{self as preview, Kind};
use pauli_riskrt_demo::sell_binding::{
    SELL_FIXTURE_PORTFOLIO,
    admission::{Observation, PreviewAdmission, RiskInputs},
    simulation::{Scenario, StopAfter},
};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_pauli::durable::DurableReviewer;
use std::{error::Error, fs, path::Path};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [action, root, digest, scenario, kind, size, bps, floor] = args.as_slice() else {
        return Err("usage: capture|reserve|execute|consumed|marker|report|recover ROOT DIGEST full|partial|zero passive|ioc SIZE BPS FLOOR".into());
    };
    let root = Path::new(root);
    let path = root.join("diagnostic.json");
    let kind = match kind.as_str() {
        "passive" => Kind::Passive,
        "ioc" => Kind::Ioc,
        _ => return Err("unknown sell policy".into()),
    };
    let controls = fixture::controls(kind, size, bps.parse()?, floor);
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
    let (policy, snapshot) = fixture::risk();
    let inventory = fixture::inventory(fixture::RESERVE_MS);
    let a = PreviewAdmission::load(
        &path,
        digest,
        &controls,
        RiskInputs {
            inventory: &inventory,
            policy: &policy,
            snapshot: &snapshot,
        },
    )?;
    let locks = root.join("locks");
    let journal = root.join("fixture.riskj");
    let directory = root.join("execution");
    let result = if action == "reserve" {
        fs::create_dir(&locks)?;
        let lease = PortfolioLease::acquire(&locks, SELL_FIXTURE_PORTFOLIO)?;
        let mut r = DurableReviewer::create(&journal, SELL_FIXTURE_PORTFOLIO, 16)?;
        a.reserve(&mut r, &lease, fixture::RESERVE_MS)?
    } else {
        let lease = PortfolioLease::acquire(&locks, SELL_FIXTURE_PORTFOLIO)?;
        let mut r = DurableReviewer::recover(&journal, SELL_FIXTURE_PORTFOLIO)?;
        // Independently reconstruct the original fictional admission inputs.
        let view = fixture::fresh(&fixture::capture(controls)?);
        let inventory = fixture::inventory(fixture::EXECUTE_MS);
        let observation = Observation {
            view: &view,
            inventory: &inventory,
            policy: &policy,
            risk_snapshot: &snapshot,
            now_ms: fixture::EXECUTE_MS,
        };
        match action.as_str() {
            "recover" => a.recover(&directory, scenario, &r, &lease, observation)?,
            "execute" | "consumed" | "marker" | "report" => {
                let stop = match action.as_str() {
                    "consumed" => StopAfter::Consumed,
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
