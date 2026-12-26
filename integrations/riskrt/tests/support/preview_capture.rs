use pauli_coinbase::authenticated::{OrderPreview, PassivePreviewResponse};
use pauli_intent::context::PreflightContext;
use pauli_intent::decimal::ExactDecimal as D;
use pauli_intent::market::passive::PassiveSnapshot;
use pauli_intent::passive_preview::{self as preview, Capture, Controls, Source};

pub fn capture(controls: Controls) -> Result<Capture, Box<dyn std::error::Error>> {
    let initial_market: PassiveSnapshot = serde_json::from_str(include_str!(
        "../../../../crates/pauli-intent/fixtures/btc-ioc.json"
    ))?;
    let mut initial_context: PreflightContext = serde_json::from_str(include_str!(
        "../../../../crates/pauli-intent/fixtures/preflight.json"
    ))?;
    initial_context.product_observed_at = 1;
    initial_context.permissions_observed_at = 1;
    initial_context.balances_observed_at = 1;
    initial_context.balances[0].available = "1000".into();
    let selected_at_ms = 1200;
    let candidate = preview::select(&controls, &initial_context, &initial_market, selected_at_ms)?;
    let plan = candidate.plan();
    let gross = D::parse(&plan.limit_notional_usd)?;
    let fee = gross.checked_mul(D::parse("0.005")?)?;
    let response = PassivePreviewResponse {
        preview: OrderPreview {
            errs: vec![],
            warning: vec![],
            preview_id: Some("fictional-preview-only".into()),
            order_total: Some(gross.checked_add(fee)?.to_string()),
            commission_total: Some(fee.to_string()),
        },
        base_size: Some(plan.base_size.clone()),
        est_average_filled_price: Some(plan.limit_usd.clone()),
    };
    let mut final_context = initial_context.clone();
    final_context.product_observed_at = 2;
    final_context.permissions_observed_at = 2;
    final_context.balances_observed_at = 2;
    let mut final_market = initial_market.clone();
    final_market.book.requested_at_ms = 2000;
    final_market.book.venue_time_ms = 2050;
    final_market.book.received_at_ms = 2100;
    Ok(Capture {
        source: Source::Fixture,
        controls,
        initial_context,
        initial_market,
        selected_at_ms,
        preview_started_at_ms: 1250,
        preview_finished_at_ms: 1400,
        response,
        final_context,
        final_market,
        finished_at_ms: 2200,
    })
}
