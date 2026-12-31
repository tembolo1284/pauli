//! Only fictional observations; no environment files, credentials or transport.
#[allow(dead_code)]
#[path = "eth_fixture.rs"]
pub mod f;

use pauli_coinbase::authenticated::eth::EthPreviewResponse;
use pauli_intent::{
    context::PreflightContext,
    decimal::ExactDecimal as D,
    eth_preview::{self as preview, Capture, Controls, Kind, Observation},
    ioc_preview::Source,
};
use pauli_riskrt_demo::eth_binding::ETH_FIXTURE_PORTFOLIO;
use std::error::Error;

pub fn controls(kind: &str) -> Controls {
    let (kind, amount, distance_bps, price_bound_usd) = match kind {
        "passive-buy" => (Kind::PassiveBuy, "50", 8, "3550.00"),
        "ioc-buy" => (Kind::IocBuy, "25", 3, "3550.00"),
        "passive-sell" => (Kind::PassiveSell, "0.004", 5, "3400.00"),
        "ioc-sell" => (Kind::IocSell, "0.004", 3, "3400.00"),
        _ => panic!("unknown fixture kind"),
    };
    Controls {
        portfolio_id: ETH_FIXTURE_PORTFOLIO.into(),
        kind,
        amount: amount.into(),
        distance_bps,
        price_bound_usd: price_bound_usd.into(),
    }
}

pub fn view(c: &Controls, now: u64) -> Observation {
    let market = f::market(now);
    let p = &market.product;
    let mut context: PreflightContext = serde_json::from_str(include_str!(
        "../../../../crates/pauli-intent/fixtures/preflight.json"
    ))
    .unwrap();
    context.product.product_id = p.product_id.clone();
    context.product.base_currency = p.base_currency_id.clone();
    context.product.base_increment = p.base_increment.clone();
    context.product.price_increment = p.price_increment.clone();
    context.product.base_min_size = p.base_min_size.clone();
    context.product.quote_min_size = p.quote_min_size.clone();
    context.product_observed_at = now / 1000;
    context.permissions_observed_at = now / 1000;
    context.balances_observed_at = now / 1000;
    context.binding.portfolio_id = c.portfolio_id.clone();
    context.balances[0].portfolio_id = c.portfolio_id.clone();
    context.balances[0].currency = if c.kind.is_buy() { "USD" } else { "ETH" }.into();
    context.balances[0].available = if c.kind.is_buy() { "50" } else { "0.010001" }.into();
    Observation {
        account_id: "e8a30000-0000-4000-8000-000000000002".into(),
        context,
        market,
    }
}

pub fn capture(c: Controls) -> Result<Capture, Box<dyn Error>> {
    let selected_at_ms = f::NOW - 1000;
    let initial = view(&c, selected_at_ms);
    let selected = preview::select(&c, &initial, selected_at_ms)?;
    let plan = selected.plan();
    let price = match c.kind {
        Kind::PassiveBuy | Kind::PassiveSell => &plan.limit_usd,
        Kind::IocBuy => &initial.market.book.ask_price,
        Kind::IocSell => &initial.market.book.bid_price,
    }
    .clone();
    let gross = D::parse(&plan.base_size)?.checked_mul(D::parse(&price)?)?;
    let fee = gross.checked_mul(D::parse("0.005")?)?;
    let total = if c.kind.is_buy() {
        gross.checked_add(fee)?
    } else {
        gross.checked_sub(fee)?
    };
    Ok(Capture {
        source: Source::Fixture,
        final_observation: view(&c, f::NOW),
        controls: c,
        initial,
        selected_at_ms,
        preview_started_at_ms: selected_at_ms + 50,
        preview_finished_at_ms: selected_at_ms + 200,
        final_collection_started_at_ms: selected_at_ms + 300,
        finished_at_ms: f::NOW,
        response: EthPreviewResponse {
            errs: vec![],
            warning: vec![],
            preview_id: Some("fictional-eth-admission".into()),
            base_size: Some(plan.base_size.clone()),
            quote_size: Some(gross.to_string()),
            est_average_filled_price: Some(price),
            order_total: Some(total.to_string()),
            commission_total: Some(fee.to_string()),
        },
    })
}
