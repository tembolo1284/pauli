//! Fresh-process fixture demonstration. No authenticated or trading mode.
#[path = "support/eth_admission_fixture.rs"]
mod fixture;

use fixture::f;
use pauli_intent::eth_preview;
use pauli_riskrt_demo::eth_binding::{
    ETH_FIXTURE_PORTFOLIO,
    admission::{Observation, PreviewAdmission, RiskInputs},
    simulation::{Scenario, StopAfter},
};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_pauli::durable::DurableReviewer;
use std::{error::Error, fs, path::Path};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [action, root, kind, scenario] = args.as_slice() else {
        return Err("usage: reserve|execute|claimed|consumed|marker|report|recover NEW_FIXTURE_ROOT KIND full|partial|zero".into());
    };
    if !["passive-buy", "ioc-buy", "passive-sell", "ioc-sell"].contains(&kind.as_str()) {
        return Err("unknown ETH policy".into());
    }
    let scenario = match scenario.as_str() {
        "full" => Scenario::Full,
        "partial" => Scenario::Partial,
        "zero" => Scenario::Zero,
        _ => return Err("unknown ETH scenario".into()),
    };
    let root = Path::new(root);
    let path = root.join("preview.json");
    let journal = root.join("fictional-eth.riskj");
    let locks = root.join("locks");
    let c = fixture::controls(kind);
    let digest = if action == "reserve" {
        fs::create_dir(root)?;
        fs::create_dir(&locks)?;
        eth_preview::save(&path, &fixture::capture(c.clone())?)?
    } else {
        // Recompute the independently selected fixture digest in disposable
        // test memory, rather than accepting whatever file is on disk.
        use sha2::{Digest, Sha256};
        format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&eth_preview::evaluate(
                &fixture::capture(c.clone())?
            )?)?)
        )
    };
    let (policy, snapshot) = f::risk();
    let a = PreviewAdmission::load(
        &path,
        &digest,
        "eth-preview-admission",
        &c,
        RiskInputs {
            inventory: &f::inventory(f::NOW),
            policy: &policy,
            snapshot: &snapshot,
        },
    )?;
    let lease = PortfolioLease::acquire(&locks, ETH_FIXTURE_PORTFOLIO)?;
    let receipt = if action == "reserve" {
        let mut r = DurableReviewer::create(&journal, ETH_FIXTURE_PORTFOLIO, 16)?;
        a.reserve(&mut r, &lease, f::NOW)?
    } else {
        let mut r = DurableReviewer::recover(&journal, ETH_FIXTURE_PORTFOLIO)?;
        let current = fixture::view(&c, f::FRESH);
        let inventory = f::inventory(f::FRESH);
        let o = Observation {
            view: &current,
            inventory: &inventory,
            policy: &policy,
            snapshot: &snapshot,
            now_ms: f::FRESH,
        };
        let directory = root.join("fictional-execution");
        if action == "recover" {
            a.recover(&directory, scenario, &r, &lease, o)?
        } else {
            let stop = match action.as_str() {
                "execute" => StopAfter::Complete,
                "claimed" => StopAfter::Claimed,
                "consumed" => StopAfter::Consumed,
                "marker" => StopAfter::Marker,
                "report" => StopAfter::Report,
                _ => return Err("unknown ETH fixture action".into()),
            };
            a.execute(&directory, scenario, &mut r, &lease, o, stop)?
        }
    };
    println!("{}", serde_json::to_string_pretty(&receipt)?);
    Ok(())
}
