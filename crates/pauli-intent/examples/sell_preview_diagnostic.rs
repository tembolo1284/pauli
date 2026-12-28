//! Offline/replay by default; explicit --view-only is the only network mode.

use std::path::Path;
use std::time::Instant;

use pauli_coinbase::PublicClient;
use pauli_coinbase::authenticated::{OrderPreview, ReadOnlyClient, sell::SellPreviewResponse};
use pauli_coinbase::book::now_millis;
use pauli_intent::collection::project_base_snapshot;
use pauli_intent::context::PreflightContext;
use pauli_intent::decimal::ExactDecimal as D;
use pauli_intent::ioc_preview::{MAX_WINDOW_MS, Source};
use pauli_intent::market::ioc::Snapshot;
use pauli_intent::sell_preview::{self as preview, Capture, Controls, Kind, Observation};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const PORTFOLIO: &str = "44444444-4444-4444-4444-444444444444";
const ACCOUNT: &str = "55555555-5555-5555-5555-555555555555";

fn controls(portfolio: &str, kind: &str, size: &str, bps: &str, floor: &str) -> Result<Controls> {
    let kind = match kind {
        "passive" => Kind::Passive,
        "ioc" => Kind::Ioc,
        _ => return Err("kind must be passive or ioc".into()),
    };
    if bps.is_empty() || !bps.bytes().all(|b| b.is_ascii_digit()) {
        return Err("distance must be an unsigned integer".into());
    }
    let controls = Controls {
        portfolio_id: portfolio.into(),
        kind,
        base_size: size.into(),
        distance_bps: bps.parse()?,
        hard_floor_usd: floor.into(),
    };
    controls.validate()?;
    Ok(controls)
}

fn fixture(controls: Controls) -> Result<Capture> {
    let market: Snapshot = serde_json::from_str(include_str!("../fixtures/btc-ioc.json"))?;
    let mut context: PreflightContext =
        serde_json::from_str(include_str!("../fixtures/preflight.json"))?;
    context.product_observed_at = 1;
    context.permissions_observed_at = 1;
    context.balances_observed_at = 1;
    context.binding.portfolio_id = PORTFOLIO.into();
    context.balances[0].portfolio_id = PORTFOLIO.into();
    context.balances[0].currency = "BTC".into();
    context.balances[0].available = "0.001500009".into();
    let initial = Observation {
        account_id: ACCOUNT.into(),
        context,
        market,
    };
    let selected_at_ms = 1200;
    let candidate = preview::select(&controls, &initial, selected_at_ms)?;
    let plan = candidate.plan();
    let price = match controls.kind {
        Kind::Passive => &plan.limit_usd,
        Kind::Ioc => &plan.bid_usd,
    };
    let gross = D::parse(&plan.base_size)?.checked_mul(D::parse(price)?)?;
    let fee = gross.checked_mul(D::parse("0.005")?)?;
    let net = gross.checked_mul(D::parse("0.995")?)?;
    let response = SellPreviewResponse {
        preview: OrderPreview {
            errs: vec![],
            warning: vec![],
            preview_id: Some("fictional-sell-preview".into()),
            order_total: Some(net.to_string()),
            commission_total: Some(fee.to_string()),
        },
        base_size: Some(plan.base_size.clone()),
        quote_size: Some(gross.to_string()),
        est_average_filled_price: Some(price.clone()),
    };
    let mut final_observation = initial.clone();
    final_observation.context.product_observed_at = 2;
    final_observation.context.permissions_observed_at = 2;
    final_observation.context.balances_observed_at = 2;
    final_observation.market.book.requested_at_ms = 2000;
    final_observation.market.book.venue_time_ms = 2050;
    final_observation.market.book.received_at_ms = 2100;
    Ok(Capture {
        source: Source::Fixture,
        controls,
        initial,
        selected_at_ms,
        preview_started_at_ms: 1250,
        preview_finished_at_ms: 1400,
        response,
        final_collection_started_at_ms: 1500,
        final_observation,
        finished_at_ms: 2200,
    })
}

fn collect(public: &PublicClient, private: &ReadOnlyClient) -> Result<Observation> {
    let snapshot = private.collect_snapshot(public, "BTC-USD")?;
    let product = snapshot.product.product.clone();
    let (base, account_id) = project_base_snapshot(snapshot)?;
    let book = public.get_top_of_book("BTC-USD")?;
    Ok(Observation {
        account_id,
        context: base.context,
        market: Snapshot { product, book },
    })
}

fn view(controls: Controls) -> Result<Capture> {
    let public = PublicClient::new()?;
    let private = ReadOnlyClient::from_env_file(".env_dev")?;
    let initial = collect(&public, &private)?;
    let timer = Instant::now();
    let selected_at_ms = now_millis()?;
    let candidate = preview::select(&controls, &initial, selected_at_ms)?;
    let preview_started_at_ms = now_millis()?;
    preview::validate_preview_start(&controls, &initial, &candidate, preview_started_at_ms)?;
    let response = private.preview_spot_sell(candidate.request())?;
    let preview_finished_at_ms = now_millis()?;
    let final_collection_started_at_ms = now_millis()?;
    let final_observation = collect(&public, &private)?;
    let finished_at_ms = now_millis()?;
    let elapsed = timer.elapsed().as_millis();
    let wall = finished_at_ms
        .checked_sub(selected_at_ms)
        .ok_or("clock reversed")?;
    if elapsed > u128::from(MAX_WINDOW_MS) || elapsed.abs_diff(u128::from(wall)) > 250 {
        return Err("monotonic diagnostic window expired".into());
    }
    Ok(Capture {
        source: Source::ViewOnlyObservation,
        controls,
        initial,
        selected_at_ms,
        preview_started_at_ms,
        preview_finished_at_ms,
        response,
        final_collection_started_at_ms,
        final_observation,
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
    let digest = preview::save(path, capture)?;
    let record = preview::evaluate(capture)?;
    println!("estimate={}", record["estimate"]);
    println!("diagnostic_sha256={digest}");
    println!("SELL PREVIEW DIAGNOSTIC PASSED ({:?})", capture.source);
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [mode, kind, size, bps, floor, output] if mode == "--offline" => {
            let path = Path::new(output);
            unused(path)?;
            publish(
                path,
                &fixture(controls(PORTFOLIO, kind, size, bps, floor)?)?,
            )?;
        }
        [mode, portfolio, kind, size, bps, floor, output] if mode == "--view-only" => {
            let path = Path::new(output);
            unused(path)?;
            publish(path, &view(controls(portfolio, kind, size, bps, floor)?)?)?;
        }
        [mode, path] if mode == "--verify" => {
            println!("diagnostic_sha256={}", preview::verify(Path::new(path))?);
            println!("READ-ONLY SELL DIAGNOSTIC REPLAY PASSED");
        }
        _ => {
            return Err("expected --offline KIND BASE_SIZE BPS FLOOR NEW_PATH; \
            --view-only PORTFOLIO KIND BASE_SIZE BPS FLOOR NEW_PATH; or --verify PATH"
                .into());
        }
    }
    println!("No risk approval, reservation, order submission or cancellation.");
    Ok(())
}

#[cfg(test)]
#[path = "sell_preview_diagnostic/tests.rs"]
mod tests;
