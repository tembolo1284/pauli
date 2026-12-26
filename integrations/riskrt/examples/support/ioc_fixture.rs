//! Fictional IOC market observations and risk policy, never account data.
#[allow(dead_code)]
#[path = "policy_fixture.rs"]
mod passive_fixture;

use pauli_intent::budget::OfflineBudget;
use pauli_intent::market::{MarketPolicy, ioc::Snapshot};
use pauli_riskrt_demo::ioc_binding::{IOC_FIXTURE_PORTFOLIO, IocProposal, IocProposalInputs};
use riskrt_crypto::{Policy, Snapshot as RiskSnapshot};
use std::error::Error;

pub use passive_fixture::{FRESH_NOW, NOW};

pub fn original() -> Snapshot {
    let p = passive_fixture::original();
    Snapshot {
        product: p.product,
        book: p.book,
    }
}

pub fn fresh() -> Snapshot {
    let p = passive_fixture::fresh();
    Snapshot {
        product: p.product,
        book: p.book,
    }
}

pub fn proposal(budget: &str, slippage: u16, ceiling: &str) -> Result<IocProposal, Box<dyn Error>> {
    IocProposal::build(
        &original(),
        IocProposalInputs {
            logical_proposal_id: "synthetic-ioc-1",
            leg_id: "spot-leg",
            observed_at_ms: NOW,
            valid_until: NOW / 1000 + 10,
            market_policy: MarketPolicy {
                max_quote_age_ms: 500,
                max_round_trip_ms: 300,
                max_future_skew_ms: 0,
                max_spread_basis_points: 10,
            },
            budget: OfflineBudget::from_usd(budget)?,
            slippage_bps: slippage,
            hard_ceiling_usd: ceiling,
        },
    )
}

pub fn risk() -> (Policy, RiskSnapshot) {
    let (mut p, mut s) = passive_fixture::risk();
    p.portfolio_id = IOC_FIXTURE_PORTFOLIO.into();
    s.portfolio_id = IOC_FIXTURE_PORTFOLIO.into();
    (p, s)
}
