//! All observations are fictional. No venue or credential access.
#[allow(dead_code)]
#[path = "sell_fixture.rs"]
mod synthetic;
use pauli_coinbase::authenticated::{OrderPreview, sell::SellPreviewResponse};
use pauli_intent::{
    context::PreflightContext,
    decimal::ExactDecimal as D,
    ioc_preview::Source,
    market::sell::InventoryObservation,
    sell_preview::{self as preview, Capture, Controls, Kind, Observation},
};
use pauli_riskrt_demo::sell_binding::SELL_FIXTURE_PORTFOLIO;
use riskrt_crypto::{Policy, Snapshot};
use std::error::Error;

pub const RESERVE_MS: u64 = 2200;
pub const EXECUTE_MS: u64 = 3200;

pub fn controls(kind: Kind, size: &str, bps: u16, floor: &str) -> Controls {
    Controls {
        portfolio_id: SELL_FIXTURE_PORTFOLIO.into(),
        kind,
        base_size: size.into(),
        distance_bps: bps,
        hard_floor_usd: floor.into(),
    }
}

pub fn capture(controls: Controls) -> Result<Capture, Box<dyn Error>> {
    let market = synthetic::market(1200);
    let mut context: PreflightContext = serde_json::from_str(include_str!(
        "../../../../crates/pauli-intent/fixtures/preflight.json"
    ))?;
    context.product_observed_at = 1;
    context.permissions_observed_at = 1;
    context.balances_observed_at = 1;
    context.binding.portfolio_id = SELL_FIXTURE_PORTFOLIO.into();
    context.balances[0].portfolio_id = SELL_FIXTURE_PORTFOLIO.into();
    context.balances[0].currency = "BTC".into();
    context.balances[0].available = "0.001500009".into();
    let initial = Observation {
        account_id: "55555555-5555-5555-5555-555555555555".into(),
        context,
        market,
    };
    let selected = preview::select(&controls, &initial, 1200)?;
    let plan = selected.plan();
    let price = match controls.kind {
        Kind::Passive => &plan.limit_usd,
        Kind::Ioc => &plan.bid_usd,
    };
    let gross = D::parse(&plan.base_size)?.checked_mul(D::parse(price)?)?;
    let fee = gross.checked_mul(D::parse("0.005")?)?;
    let response = SellPreviewResponse {
        preview: OrderPreview {
            errs: vec![],
            warning: vec![],
            preview_id: Some("fictional-sell-admission".into()),
            order_total: Some(gross.checked_sub(fee)?.to_string()),
            commission_total: Some(fee.to_string()),
        },
        base_size: Some(plan.base_size.clone()),
        quote_size: Some(gross.to_string()),
        est_average_filled_price: Some(price.clone()),
    };
    let final_observation = next(&initial);
    Ok(Capture {
        source: Source::Fixture,
        controls,
        initial,
        selected_at_ms: 1200,
        preview_started_at_ms: 1250,
        preview_finished_at_ms: 1400,
        response,
        final_collection_started_at_ms: 1500,
        final_observation,
        finished_at_ms: RESERVE_MS,
    })
}

fn next(o: &Observation) -> Observation {
    let mut o = o.clone();
    o.context.product_observed_at += 1;
    o.context.permissions_observed_at += 1;
    o.context.balances_observed_at += 1;
    o.market.book.requested_at_ms += 1000;
    o.market.book.venue_time_ms += 1000;
    o.market.book.received_at_ms += 1000;
    o
}

pub fn fresh(c: &Capture) -> Observation {
    next(&c.final_observation)
}

pub fn inventory(now: u64) -> InventoryObservation {
    synthetic::inventory(now)
}

pub fn risk() -> (Policy, Snapshot) {
    let (p, mut s) = synthetic::risk();
    s.observed_at = RESERVE_MS / 1000;
    for asset in s.assets.values_mut() {
        asset.mark_observed_at = s.observed_at;
    }
    (p, s)
}
