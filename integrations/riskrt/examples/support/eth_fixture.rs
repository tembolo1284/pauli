//! Synthetic book, inventory and two-asset risk evidence.
use pauli_intent::{
    budget::OfflineBudget,
    market::{
        MarketPolicy,
        ioc::Snapshot as Market,
        sell::{InventoryObservation, SellPolicy},
    },
    spot_contract::{SpotContract, SpotProduct},
};
use pauli_riskrt_demo::eth_binding::{Controls, ETH_FIXTURE_PORTFOLIO, Inputs, Proposal};
use riskrt_crypto::{Asset, AssetState, Policy, ProductLimits, Snapshot, Units};
use std::{collections::BTreeMap, error::Error};

pub const NOW: u64 = 1_000_200;
pub const FRESH: u64 = NOW + 1_000;
pub const ETH: Units = Units {
    quantity_atoms: 2,
    quantity_scale: 6,
    price_atoms: 5,
    price_scale: 2,
};
pub const BTC: Units = Units {
    quantity_atoms: 1,
    quantity_scale: 8,
    price_atoms: 1,
    price_scale: 2,
};

pub fn market(now: u64) -> Market {
    let mut v: Market = serde_json::from_str(include_str!(
        "../../../../crates/pauli-intent/fixtures/eth-spot-contract.json"
    ))
    .unwrap();
    v.book.requested_at_ms = now - 200;
    v.book.venue_time_ms = now - 150;
    v.book.received_at_ms = now - 100;
    v
}

pub fn inventory(now: u64) -> InventoryObservation {
    let mut v: InventoryObservation = serde_json::from_str(include_str!(
        "../../../../crates/pauli-intent/fixtures/eth-sell-inventory.json"
    ))
    .unwrap();
    v.observed_at_ms = now - 50;
    v
}

pub fn controls(kind: &str) -> Result<Controls, Box<dyn Error>> {
    Ok(match kind {
        "passive-buy" => Controls::PassiveBuy {
            budget: OfflineBudget::from_usd("50")?,
            offset_bps: 8,
            ceiling: "3550.00".into(),
        },
        "ioc-buy" => Controls::IocBuy {
            budget: OfflineBudget::from_usd("25")?,
            slippage_bps: 3,
            ceiling: "3550.00".into(),
        },
        "passive-sell" => Controls::Sell {
            size: "0.004".into(),
            floor: "3400.00".into(),
            policy: SellPolicy::Passive { offset_bps: 5 },
        },
        "ioc-sell" => Controls::Sell {
            size: "0.004".into(),
            floor: "3400.00".into(),
            policy: SellPolicy::Ioc { slippage_bps: 3 },
        },
        _ => return Err("unknown ETH fixture policy".into()),
    })
}

pub fn propose(
    logical: &str,
    market: &Market,
    inventory: &InventoryObservation,
    controls: Controls,
) -> Result<Proposal, Box<dyn Error>> {
    Proposal::build(
        &SpotContract::from_public(SpotProduct::Eth, &market.product)?,
        market,
        inventory,
        Inputs {
            logical_id: logical,
            leg_id: "spot",
            now_ms: NOW,
            valid_until: NOW / 1000 + 10,
            market_policy: MarketPolicy {
                max_quote_age_ms: 500,
                max_round_trip_ms: 300,
                max_future_skew_ms: 0,
                max_spread_basis_points: 10,
            },
            controls,
        },
    )
}

pub fn risk() -> (Policy, Snapshot) {
    let limits = |units| ProductLimits {
        units,
        max_order_lots: 100_000,
        max_order_cents: 10_000,
        max_position_cents: 100_000,
    };
    let state = |units, position_lots, available_lots, mark_ticks| AssetState {
        units,
        position_lots,
        available_lots,
        mark_ticks,
        mark_observed_at: NOW / 1000,
    };
    (
        Policy {
            enabled: true,
            version: 1,
            portfolio_id: ETH_FIXTURE_PORTFOLIO.into(),
            max_age_seconds: 5,
            max_price_deviation_bps: 100,
            fee_buffer_bps: 100,
            max_gross_position_cents: 100_000,
            products: BTreeMap::from([(Asset::Btc, limits(BTC)), (Asset::Eth, limits(ETH))]),
        },
        Snapshot {
            version: 1,
            portfolio_id: ETH_FIXTURE_PORTFOLIO.into(),
            observed_at: NOW / 1000,
            complete_and_idle: true,
            available_usd_cents: 5_000,
            assets: BTreeMap::from([
                (Asset::Btc, state(BTC, 50_000, 50_000, 4_691_800)),
                (Asset::Eth, state(ETH, 10_001, 5_000, 70_002)),
            ]),
        },
    )
}
