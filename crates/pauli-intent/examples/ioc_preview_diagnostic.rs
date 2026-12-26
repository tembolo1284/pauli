//! Independent configurable marketable IOC preview diagnostic.
//! Only --view-only contacts the venue; --offline and --verify never do.

use std::path::Path;
use std::time::Instant;

use pauli_coinbase::PublicClient;
use pauli_coinbase::authenticated::{OrderPreview, ReadOnlyClient, ioc::IocResponse};
use pauli_coinbase::book::now_millis;
use pauli_intent::collection::project_snapshot;
use pauli_intent::context::PreflightContext;
use pauli_intent::decimal::ExactDecimal as D;
use pauli_intent::ioc_preview::{self as preview, Capture, Controls, MAX_WINDOW_MS, Source};
use pauli_intent::market::ioc::Snapshot;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const FIXTURE_PORTFOLIO: &str = "11111111-1111-1111-1111-111111111111";

fn controls(portfolio: &str, budget: &str, slippage: &str, ceiling: &str) -> Result<Controls> {
    if slippage.is_empty() || !slippage.bytes().all(|b| b.is_ascii_digit()) {
        return Err("slippage must be an unsigned integer".into());
    }
    // Reject invalid operator controls before opening a credential file.
    pauli_intent::budget::OfflineBudget::from_usd(budget)?;
    pauli_coinbase::parse_increment(ceiling)?;
    pauli_intent::identity::ExecutionIdentity::new("preview-diagnostic", "spot", portfolio)?;
    let slippage_bps = slippage.parse()?;
    if slippage_bps > pauli_intent::market::ioc_policy::MAX_SLIPPAGE_BPS {
        return Err("slippage exceeds 50 basis points".into());
    }
    Ok(Controls {
        portfolio_id: portfolio.into(),
        budget_usd: budget.into(),
        slippage_bps,
        ceiling_usd: ceiling.into(),
    })
}

fn fixture(controls: Controls) -> Result<Capture> {
    let initial_market: Snapshot = serde_json::from_str(include_str!("../fixtures/btc-ioc.json"))?;
    let mut initial_context: PreflightContext =
        serde_json::from_str(include_str!("../fixtures/preflight.json"))?;
    initial_context.product_observed_at = 1;
    initial_context.permissions_observed_at = 1;
    initial_context.balances_observed_at = 1;
    initial_context.balances[0].available = "1000".into();
    let selected_at_ms = 1200;
    let candidate = preview::select(&controls, &initial_context, &initial_market, selected_at_ms)?;
    let plan = candidate.plan();
    let gross = D::parse(&plan.limit_notional_usd)?;
    let fee = gross.checked_mul(D::parse("0.005")?)?;
    let response = IocResponse {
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
        final_collection_started_at_ms: 1500,
        final_context,
        final_market,
        finished_at_ms: 2200,
    })
}

fn collect(
    public: &PublicClient,
    private: &ReadOnlyClient,
) -> Result<(PreflightContext, Snapshot)> {
    let observations = private.collect_snapshot(public, "BTC-USD")?;
    let product = observations.product.product.clone();
    let context = project_snapshot(observations)?.context;
    let book = public.get_top_of_book("BTC-USD")?;
    Ok((context, Snapshot { product, book }))
}

fn view(controls: Controls) -> Result<Capture> {
    let public = PublicClient::new()?;
    let private = ReadOnlyClient::from_env_file(".env_dev")?;
    let (initial_context, initial_market) = collect(&public, &private)?;
    let timer = Instant::now();
    let selected_at_ms = now_millis()?;
    let candidate = preview::select(&controls, &initial_context, &initial_market, selected_at_ms)?;
    let preview_started_at_ms = now_millis()?;
    preview::validate_preview_start(
        &controls,
        &initial_context,
        &initial_market,
        &candidate,
        preview_started_at_ms,
    )?;
    let response = private.preview_ioc_buy(candidate.request())?;
    let preview_finished_at_ms = now_millis()?;
    let final_collection_started_at_ms = now_millis()?;
    let (final_context, final_market) = collect(&public, &private)?;
    let finished_at_ms = now_millis()?;
    let elapsed = timer.elapsed().as_millis();
    let wall_elapsed = finished_at_ms
        .checked_sub(selected_at_ms)
        .ok_or("clock reversed")?;
    if elapsed > u128::from(MAX_WINDOW_MS) || elapsed.abs_diff(u128::from(wall_elapsed)) > 250 {
        return Err("monotonic diagnostic window expired".into());
    }
    Ok(Capture {
        source: Source::ViewOnlyObservation,
        controls,
        initial_context,
        initial_market,
        selected_at_ms,
        preview_started_at_ms,
        preview_finished_at_ms,
        response,
        final_collection_started_at_ms,
        final_context,
        final_market,
        finished_at_ms,
    })
}

fn unused(path: &Path) -> Result<()> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
        Ok(_) => return Err("diagnostic path already exists".into()),
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if !parent.is_dir() {
        return Err("diagnostic parent must already exist".into());
    }
    Ok(())
}

fn publish(path: &Path, capture: &Capture) -> Result<()> {
    let id = preview::save(path, capture)?;
    let record = preview::evaluate(capture)?;
    let plan = &record["initial_plan"];
    println!(
        "limit={} quantity={} budget_cents={} reserve_cents={}",
        plan["limit_usd"],
        plan["base_size"],
        plan["modeled_budget_cents"],
        plan["modeled_total_reserve_cents"]
    );
    println!("diagnostic_sha256={id}");
    println!("IOC PREVIEW DIAGNOSTIC PASSED ({:?})", capture.source);
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [mode, budget, slippage, ceiling, output] if mode == "--offline" => {
            let path = Path::new(output);
            unused(path)?;
            publish(
                path,
                &fixture(controls(FIXTURE_PORTFOLIO, budget, slippage, ceiling)?)?,
            )?;
        }
        [mode, portfolio, budget, slippage, ceiling, output] if mode == "--view-only" => {
            let path = Path::new(output);
            unused(path)?;
            publish(
                path,
                &view(controls(portfolio, budget, slippage, ceiling)?)?,
            )?;
        }
        [mode, path] if mode == "--verify" => {
            println!("diagnostic_sha256={}", preview::verify(Path::new(path))?);
            println!("READ-ONLY DIAGNOSTIC REPLAY PASSED");
        }
        _ => {
            return Err("expected --offline BUDGET SLIPPAGE_BPS CEILING NEW_PATH; \
            --view-only EXPECTED_PORTFOLIO BUDGET SLIPPAGE_BPS CEILING NEW_PATH; \
            or --verify PATH"
                .into());
        }
    }
    println!("No risk approval, reservation, order submission or cancellation.");
    Ok(())
}

#[cfg(test)]
#[path = "ioc_preview_diagnostic/tests.rs"]
mod tests;
