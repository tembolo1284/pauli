//! Entirely fictional observations shared by the example and tests.
#[allow(dead_code)]
#[path = "policy_fixture.rs"]
mod synthetic_policy;

use pauli_coinbase::authenticated::{OrderPreview, ioc::IocResponse};
use pauli_intent::{
    context::PreflightContext,
    decimal::ExactDecimal as D,
    ioc_preview::{self as preview, Capture, Controls, Source},
    market::ioc::Snapshot as MarketSnapshot,
};
use pauli_riskrt_demo::ioc_binding::IOC_FIXTURE_PORTFOLIO;
use riskrt_crypto::{Policy, Snapshot};
use std::error::Error;

pub const RESERVE_MS: u64 = 2200;
pub const EXECUTE_MS: u64 = 3200;

pub fn controls(budget: &str, slippage: u16, ceiling: &str) -> Controls {
    Controls {
        portfolio_id: IOC_FIXTURE_PORTFOLIO.into(),
        budget_usd: budget.into(),
        slippage_bps: slippage,
        ceiling_usd: ceiling.into(),
    }
}

pub fn capture(controls: Controls) -> Result<Capture, Box<dyn Error>> {
    let initial_market: MarketSnapshot = serde_json::from_str(include_str!(
        "../../../../crates/pauli-intent/fixtures/btc-ioc.json"
    ))?;
    let mut initial_context: PreflightContext = serde_json::from_str(include_str!(
        "../../../../crates/pauli-intent/fixtures/preflight.json"
    ))?;
    initial_context.binding.portfolio_id = controls.portfolio_id.clone();
    initial_context.balances[0].portfolio_id = controls.portfolio_id.clone();
    initial_context.balances[0].available = "1000".into();
    initial_context.product_observed_at = 1;
    initial_context.permissions_observed_at = 1;
    initial_context.balances_observed_at = 1;
    let selected = preview::select(&controls, &initial_context, &initial_market, 1200)?;
    let plan = selected.plan();
    let gross = D::parse(&plan.limit_notional_usd)?;
    let fee = gross.checked_mul(D::parse("0.005")?)?;
    let response = IocResponse {
        preview: OrderPreview {
            errs: vec![],
            warning: vec![],
            preview_id: Some("fictional-ioc-review".into()),
            order_total: Some(gross.checked_add(fee)?.to_string()),
            commission_total: Some(fee.to_string()),
        },
        base_size: Some(plan.base_size.clone()),
        est_average_filled_price: Some(plan.limit_usd.clone()),
    };
    let (final_context, final_market) = next(&initial_context, &initial_market);
    Ok(Capture {
        source: Source::Fixture,
        controls,
        initial_context,
        initial_market,
        selected_at_ms: 1200,
        preview_started_at_ms: 1250,
        preview_finished_at_ms: 1400,
        response,
        final_collection_started_at_ms: 1500,
        final_context,
        final_market,
        finished_at_ms: RESERVE_MS,
    })
}

fn next(c: &PreflightContext, m: &MarketSnapshot) -> (PreflightContext, MarketSnapshot) {
    let mut c = c.clone();
    c.product_observed_at += 1;
    c.permissions_observed_at += 1;
    c.balances_observed_at += 1;
    let mut m = m.clone();
    m.book.requested_at_ms += 1000;
    m.book.venue_time_ms += 1000;
    m.book.received_at_ms += 1000;
    (c, m)
}

pub fn fresh(c: &Capture) -> (PreflightContext, MarketSnapshot) {
    next(&c.final_context, &c.final_market)
}

pub fn risk() -> (Policy, Snapshot) {
    let (mut p, mut s) = synthetic_policy::risk();
    p.portfolio_id = IOC_FIXTURE_PORTFOLIO.into();
    s.portfolio_id = IOC_FIXTURE_PORTFOLIO.into();
    s.observed_at = RESERVE_MS / 1000;
    for asset in s.assets.values_mut() {
        asset.mark_observed_at = s.observed_at;
    }
    (p, s)
}
