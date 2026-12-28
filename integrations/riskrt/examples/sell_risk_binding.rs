//! Fresh process fixture-only demonstration. Never use a live state root.
#[path = "support/sell_fixture.rs"]
mod fixture;
use pauli_intent::market::sell::SellPolicy;
use pauli_riskrt_demo::sell_binding::{
    FreshSellEvidence, SELL_FIXTURE_PORTFOLIO, consume, inspect, reserve,
};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_pauli::durable::DurableReviewer;
use std::{error::Error, fs, path::Path};

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [action, root, kind, size, bps, floor] = args.as_slice() else {
        return Err(
            "usage: reserve|consume|inspect SYNTHETIC_ROOT passive|ioc BASE_SIZE BPS FLOOR".into(),
        );
    };
    let kind = match kind.as_str() {
        "passive" => SellPolicy::Passive {
            offset_bps: bps.parse()?,
        },
        "ioc" => SellPolicy::Ioc {
            slippage_bps: bps.parse()?,
        },
        _ => return Err("invalid sell policy".into()),
    };
    let p = fixture::propose("synthetic-sell", kind, size, floor)?;
    let (policy, snapshot) = fixture::risk();
    let root = Path::new(root);
    let journal = root.join("fictional-sell.riskj");
    let locks = root.join("fictional-locks");
    let receipt = match action.as_str() {
        "reserve" => {
            fs::create_dir(root)?;
            fs::create_dir(&locks)?;
            let lease = PortfolioLease::acquire(&locks, SELL_FIXTURE_PORTFOLIO)?;
            let mut reviewer = DurableReviewer::create(&journal, SELL_FIXTURE_PORTFOLIO, 16)?;
            reserve(&p, &mut reviewer, &lease, &policy, &snapshot, fixture::NOW)?
        }
        "consume" => {
            let lease = PortfolioLease::acquire(&locks, SELL_FIXTURE_PORTFOLIO)?;
            let mut reviewer = DurableReviewer::recover(&journal, SELL_FIXTURE_PORTFOLIO)?;
            consume(
                &p,
                &mut reviewer,
                &lease,
                &policy,
                &snapshot,
                FreshSellEvidence {
                    market: &fixture::market(fixture::FRESH_NOW),
                    inventory: &fixture::inventory(fixture::FRESH_NOW),
                    now_ms: fixture::FRESH_NOW,
                },
            )?
        }
        "inspect" => {
            let lease = PortfolioLease::acquire(&locks, SELL_FIXTURE_PORTFOLIO)?;
            inspect(
                &p,
                &DurableReviewer::recover(&journal, SELL_FIXTURE_PORTFOLIO)?,
                &lease,
            )?
        }
        _ => return Err("unknown fixture action".into()),
    };
    println!("{}", serde_json::to_string_pretty(&receipt)?);
    Ok(())
}
