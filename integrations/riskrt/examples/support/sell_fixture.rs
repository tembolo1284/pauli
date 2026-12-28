//! Synthetic observations; no account credentials or live balances.
use pauli_intent::market::{
    MarketPolicy,
    ioc::Snapshot as Market,
    sell::{InventoryObservation, SellControls, SellPolicy},
};
use pauli_riskrt_demo::sell_binding::{SELL_FIXTURE_PORTFOLIO, SellProposal, SellProposalInputs};
use riskrt_crypto::{Asset, AssetState, Policy, ProductLimits, Snapshot, Units};
use std::{collections::BTreeMap, error::Error};

pub const NOW: u64 = 1_000_200;
pub const FRESH_NOW: u64 = NOW + 1000;

pub fn market(now: u64) -> Market {
    let mut m: Market = serde_json::from_str(include_str!(
        "../../../../crates/pauli-intent/fixtures/btc-ioc.json"
    ))
    .unwrap();
    m.book.requested_at_ms = now - 200;
    m.book.venue_time_ms = now - 150;
    m.book.received_at_ms = now - 100;
    m
}

pub fn inventory(now: u64) -> InventoryObservation {
    let mut i: InventoryObservation = serde_json::from_str(include_str!(
        "../../../../crates/pauli-intent/fixtures/btc-sell-inventory.json"
    ))
    .unwrap();
    i.observed_at_ms = now - 50;
    // Fractional settled and available lots exercise opposite rounding.
    i.settled_base = "0.002000009".into();
    i
}

pub fn propose(
    logical: &str,
    kind: SellPolicy,
    size: &str,
    floor: &str,
) -> Result<SellProposal, Box<dyn Error>> {
    SellProposal::build(
        &market(NOW),
        &inventory(NOW),
        SellProposalInputs {
            logical_proposal_id: logical,
            leg_id: "spot-leg",
            observed_at_ms: NOW,
            valid_until: NOW / 1000 + 10,
            market_policy: MarketPolicy {
                max_quote_age_ms: 500,
                max_round_trip_ms: 300,
                max_future_skew_ms: 0,
                max_spread_basis_points: 10,
            },
            controls: SellControls {
                base_size: size,
                hard_floor_usd: floor,
                order_policy: kind,
            },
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
    (
        Policy {
            enabled: true,
            version: 1,
            portfolio_id: SELL_FIXTURE_PORTFOLIO.into(),
            max_age_seconds: 5,
            max_price_deviation_bps: 100,
            fee_buffer_bps: 100,
            max_gross_position_cents: 100_000,
            products: BTreeMap::from([(
                Asset::Btc,
                ProductLimits {
                    units,
                    max_order_lots: 150_000,
                    max_order_cents: 10_000,
                    max_position_cents: 100_000,
                },
            )]),
        },
        Snapshot {
            version: 1,
            portfolio_id: SELL_FIXTURE_PORTFOLIO.into(),
            observed_at: NOW / 1000,
            complete_and_idle: true,
            available_usd_cents: 0,
            assets: BTreeMap::from([(
                Asset::Btc,
                AssetState {
                    units,
                    position_lots: 200_001,
                    available_lots: 150_000,
                    mark_ticks: 4_691_800,
                    mark_observed_at: NOW / 1000,
                },
            )]),
        },
    )
}
