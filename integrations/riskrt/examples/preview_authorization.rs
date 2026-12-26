//! A separate process per synthetic action. Fixed fictional clock and account.
#[allow(dead_code)]
#[path = "support/policy_fixture.rs"]
mod fixture;

use std::error::Error;
use std::fs;
use std::path::Path;

use pauli_intent::context::PreflightContext;
use pauli_intent::passive_preview::Controls;
use pauli_riskrt_demo::preview_authorization::{FIXTURE_PORTFOLIO, PreviewAuthorization};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_pauli::durable::DurableReviewer;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [action, root, diagnostic, digest, budget, offset, ceiling] = args.as_slice() else {
        return Err(
            "expected ACTION NEW_SYNTHETIC_ROOT DIAGNOSTIC SHA256 BUDGET OFFSET CEILING".into(),
        );
    };
    let root = Path::new(root);
    let controls = Controls {
        portfolio_id: FIXTURE_PORTFOLIO.into(),
        budget_usd: budget.clone(),
        offset_bps: offset.parse()?,
        ceiling_usd: ceiling.clone(),
    };
    let authorization = PreviewAuthorization::load(Path::new(diagnostic), digest, &controls)?;
    let (policy, mut snapshot) = fixture::risk();
    snapshot.observed_at = 2;
    for asset in snapshot.assets.values_mut() {
        asset.mark_observed_at = 2;
    }
    let journal = root.join("fictional-preview-risk.riskj");
    let locks = root.join("fictional-locks");
    let result = match action.as_str() {
        "reserve" => {
            fs::create_dir(root)?;
            fs::create_dir(&locks)?;
            let lease = PortfolioLease::acquire(&locks, FIXTURE_PORTFOLIO)?;
            let mut reviewer = DurableReviewer::create(&journal, FIXTURE_PORTFOLIO, 32)?;
            authorization.reserve(&mut reviewer, &lease, &policy, &snapshot, 2200)?
        }
        "consume" => {
            let lease = PortfolioLease::acquire(&locks, FIXTURE_PORTFOLIO)?;
            let mut reviewer = DurableReviewer::recover(&journal, FIXTURE_PORTFOLIO)?;
            let mut market = fixture::original();
            market.book.requested_at_ms = 3000;
            market.book.venue_time_ms = 3050;
            market.book.received_at_ms = 3100;
            let mut context: PreflightContext = serde_json::from_str(include_str!(
                "../../../crates/pauli-intent/fixtures/preflight.json"
            ))?;
            context.product_observed_at = 3;
            context.permissions_observed_at = 3;
            context.balances_observed_at = 3;
            context.balances[0].available = "1000".into();
            authorization.consume(
                &mut reviewer,
                &lease,
                &policy,
                &snapshot,
                (&context, &market),
                3200,
            )?
        }
        "inspect" => {
            let lease = PortfolioLease::acquire(&locks, FIXTURE_PORTFOLIO)?;
            let reviewer = DurableReviewer::recover(&journal, FIXTURE_PORTFOLIO)?;
            authorization.inspect(&reviewer, &lease)?
        }
        _ => return Err("unknown synthetic action".into()),
    };
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}
