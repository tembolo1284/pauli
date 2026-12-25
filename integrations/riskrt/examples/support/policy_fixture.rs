//! Fictional inputs only; never read account credentials or live journals.

use std::collections::BTreeMap;
use std::error::Error;

use pauli_intent::budget::OfflineBudget;
use pauli_intent::market::MarketPolicy;
use pauli_intent::market::passive::PassiveSnapshot;
use pauli_riskrt_demo::policy_binding::{OfflinePolicyProposal, ProposalInputs};
use riskrt_crypto::{Asset, AssetState, Policy, ProductLimits, Snapshot, Units};

pub const PORTFOLIO: &str = "11111111-1111-1111-1111-111111111111";
pub const NOW: u64 = 1_000_200;
pub const FRESH_NOW: u64 = 1_001_200;

pub fn original() -> PassiveSnapshot {
    let mut observation: PassiveSnapshot = serde_json::from_str(include_str!(
        "../../../../crates/pauli-intent/fixtures/btc-ioc.json"
    ))
    .expect("checked-in synthetic fixture");
    observation.book.requested_at_ms = 1_000_000;
    observation.book.venue_time_ms = 1_000_050;
    observation.book.received_at_ms = 1_000_100;
    observation
}

pub fn fresh() -> PassiveSnapshot {
    let mut observation = original();
    observation.book.requested_at_ms += 1000;
    observation.book.venue_time_ms += 1000;
    observation.book.received_at_ms += 1000;
    observation
}

pub fn proposal(
    budget: &str,
    offset: u32,
    ceiling: &str,
) -> Result<OfflinePolicyProposal, Box<dyn Error>> {
    OfflinePolicyProposal::build(
        &original(),
        ProposalInputs {
            logical_proposal_id: "synthetic-policy-proposal",
            leg_id: "spot-leg",
            client_order_id: "synthetic-policy-order",
            approval_id: "synthetic-policy-approval",
            portfolio_id: PORTFOLIO,
            observed_at_ms: NOW,
            valid_until: NOW / 1000 + 30,
            market_policy: MarketPolicy {
                max_quote_age_ms: 500,
                max_round_trip_ms: 300,
                max_future_skew_ms: 0,
                max_spread_basis_points: 10,
            },
            budget: OfflineBudget::from_usd(budget)?,
            offset_bps: offset,
            hard_ceiling_usd: ceiling,
        },
    )
}

pub fn risk() -> (Policy, Snapshot) {
    let units = Units {
        quantity_atoms: 1,
        quantity_scale: 8,
        price_atoms: 1,
        price_scale: 2,
    };
    let policy = Policy {
        enabled: true,
        version: 1,
        portfolio_id: PORTFOLIO.to_owned(),
        max_age_seconds: 10,
        max_price_deviation_bps: 100,
        fee_buffer_bps: 100,
        max_gross_position_cents: 120_000,
        products: BTreeMap::from([(
            Asset::Btc,
            ProductLimits {
                units,
                max_order_lots: 10_000_000,
                max_order_cents: 120_000,
                max_position_cents: 120_000,
            },
        )]),
    };
    let snapshot = Snapshot {
        version: 1,
        portfolio_id: PORTFOLIO.to_owned(),
        observed_at: NOW / 1000,
        complete_and_idle: true,
        available_usd_cents: 100_000,
        assets: BTreeMap::from([(
            Asset::Btc,
            AssetState {
                units,
                position_lots: 0,
                available_lots: 0,
                mark_ticks: 4_691_800,
                mark_observed_at: NOW / 1000,
            },
        )]),
    };
    (policy, snapshot)
}
