//! Explicit View-only preview, fixture and offline replay modes.
use std::{path::Path, time::Instant};

use pauli_coinbase::{
    PublicClient,
    authenticated::{ReadOnlyClient, eth::EthPreviewResponse},
    book::now_millis,
};
use pauli_intent::{
    collection::{project_base_snapshot, project_quote_snapshot},
    context::PreflightContext,
    decimal::ExactDecimal as D,
    eth_preview::{self as preview, Capture, Controls, Kind, Observation},
    ioc_preview::{MAX_WINDOW_MS, Source},
    market::ioc::Snapshot,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const PORTFOLIO: &str = "e8a40000-0000-4000-8000-000000000001";
const ACCOUNT: &str = "e8a40000-0000-4000-8000-000000000002";

fn controls(portfolio: &str, kind: &str, amount: &str, bps: &str, bound: &str) -> Result<Controls> {
    let kind = match kind {
        "passive-buy" => Kind::PassiveBuy,
        "ioc-buy" => Kind::IocBuy,
        "passive-sell" => Kind::PassiveSell,
        "ioc-sell" => Kind::IocSell,
        _ => return Err("unknown ETH preview kind".into()),
    };
    if bps.is_empty() || !bps.bytes().all(|b| b.is_ascii_digit()) {
        return Err("distance must be an unsigned integer".into());
    }
    let c = Controls {
        portfolio_id: portfolio.into(),
        kind,
        amount: amount.into(),
        distance_bps: bps.parse()?,
        price_bound_usd: bound.into(),
    };
    c.validate()?;
    Ok(c)
}

fn fixture(c: Controls) -> Result<Capture> {
    let market: Snapshot =
        serde_json::from_str(include_str!("../fixtures/eth-spot-contract.json"))?;
    let mut context: PreflightContext =
        serde_json::from_str(include_str!("../fixtures/preflight.json"))?;
    let p = &market.product;
    context.product.product_id = p.product_id.clone();
    context.product.base_currency = p.base_currency_id.clone();
    context.product.base_increment = p.base_increment.clone();
    context.product.price_increment = p.price_increment.clone();
    context.product.base_min_size = p.base_min_size.clone();
    context.product.quote_min_size = p.quote_min_size.clone();
    context.product_observed_at = 1;
    context.permissions_observed_at = 1;
    context.balances_observed_at = 1;
    context.binding.portfolio_id = PORTFOLIO.into();
    context.balances[0].portfolio_id = PORTFOLIO.into();
    context.balances[0].currency = if c.kind.is_buy() { "USD" } else { "ETH" }.into();
    context.balances[0].available = if c.kind.is_buy() { "1000" } else { "0.010001" }.into();
    let initial = Observation {
        account_id: ACCOUNT.into(),
        context,
        market,
    };
    let candidate = preview::select(&c, &initial, 1200)?;
    let p = candidate.plan();
    let price = match c.kind {
        Kind::PassiveBuy | Kind::PassiveSell => &p.limit_usd,
        Kind::IocBuy => &initial.market.book.ask_price,
        Kind::IocSell => &initial.market.book.bid_price,
    };
    let gross = D::parse(&p.base_size)?.checked_mul(D::parse(price)?)?;
    let fee = gross.checked_mul(D::parse("0.005")?)?;
    let total = if c.kind.is_buy() {
        gross.checked_add(fee)?
    } else {
        gross.checked_sub(fee)?
    };
    let response = EthPreviewResponse {
        errs: vec![],
        warning: vec![],
        preview_id: Some("fictional-eth-preview".into()),
        base_size: Some(p.base_size.clone()),
        quote_size: Some(gross.to_string()),
        est_average_filled_price: Some(price.clone()),
        order_total: Some(total.to_string()),
        commission_total: Some(fee.to_string()),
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
        controls: c,
        initial,
        selected_at_ms: 1200,
        preview_started_at_ms: 1250,
        preview_finished_at_ms: 1400,
        response,
        final_collection_started_at_ms: 1500,
        final_observation,
        finished_at_ms: 2200,
    })
}

fn collect(public: &PublicClient, private: &ReadOnlyClient, kind: Kind) -> Result<Observation> {
    let snapshot = private.collect_snapshot(public, "ETH-USD")?;
    let product = snapshot.product.product.clone();
    let (projected, account_id) = if kind.is_buy() {
        project_quote_snapshot(snapshot)?
    } else {
        project_base_snapshot(snapshot)?
    };
    let book = public.get_top_of_book("ETH-USD")?;
    Ok(Observation {
        account_id,
        context: projected.context,
        market: Snapshot { product, book },
    })
}

fn view(c: Controls) -> Result<Capture> {
    let public = PublicClient::new()?;
    let private = ReadOnlyClient::from_env_file(".env_dev")?;
    let initial = collect(&public, &private, c.kind)?;
    let timer = Instant::now();
    let selected_at_ms = now_millis()?;
    let candidate = preview::select(&c, &initial, selected_at_ms)?;
    let preview_started_at_ms = now_millis()?;
    preview::validate_preview_start(&c, &initial, &candidate, preview_started_at_ms)?;
    // One preview call only, regardless of its outcome.
    let response = private.preview_eth_spot(candidate.request())?;
    let preview_finished_at_ms = now_millis()?;
    let final_collection_started_at_ms = now_millis()?;
    let final_observation = collect(&public, &private, c.kind)?;
    let finished_at_ms = now_millis()?;
    let elapsed = timer.elapsed().as_millis();
    let wall = finished_at_ms
        .checked_sub(selected_at_ms)
        .ok_or("clock reversed")?;
    if elapsed > u128::from(MAX_WINDOW_MS) || elapsed.abs_diff(u128::from(wall)) > 250 {
        return Err("monotonic ETH diagnostic window expired".into());
    }
    Ok(Capture {
        source: Source::ViewOnlyObservation,
        controls: c,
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
        Ok(_) => return Err("ETH diagnostic path already exists".into()),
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

fn publish(path: &Path, c: &Capture) -> Result<()> {
    let digest = preview::save(path, c)?;
    let record = preview::evaluate(c)?;
    println!("plan={}", record["initial_plan"]);
    println!("estimate={}", record["estimate"]);
    println!("diagnostic_sha256={digest}");
    println!("ETH PREVIEW DIAGNOSTIC PASSED ({:?})", c.source);
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [mode, kind, amount, bps, bound, output] if mode == "--offline" => {
            let path = Path::new(output);
            unused(path)?;
            publish(path, &fixture(controls(PORTFOLIO, kind, amount, bps, bound)?)?)?;
        }
        [mode, portfolio, kind, amount, bps, bound, output] if mode == "--view-only" => {
            let path = Path::new(output);
            unused(path)?;
            publish(path, &view(controls(portfolio, kind, amount, bps, bound)?)?)?;
        }
        [mode, path] if mode == "--verify" => {
            println!("diagnostic_sha256={}", preview::verify(Path::new(path))?);
            println!("READ-ONLY ETH DIAGNOSTIC REPLAY PASSED");
        }
        _ => return Err("expected --offline KIND AMOUNT BPS BOUND NEW_PATH; --view-only PORTFOLIO KIND AMOUNT BPS BOUND NEW_PATH; or --verify PATH".into()),
    }
    println!("No risk approval, reservation, order submission or cancellation.");
    Ok(())
}

#[cfg(test)]
#[path = "eth_preview_diagnostic/tests.rs"]
mod tests;
