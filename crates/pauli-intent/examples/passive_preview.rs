//! Independent configurable passive preview diagnostic.
//! Only --view-only contacts the venue; --offline and --verify never do.

use std::path::Path;
use std::time::Instant;

use pauli_coinbase::PublicClient;
use pauli_coinbase::authenticated::{OrderPreview, PassivePreviewResponse, ReadOnlyClient};
use pauli_coinbase::book::now_millis;
use pauli_intent::collection::project_snapshot;
use pauli_intent::context::PreflightContext;
use pauli_intent::decimal::ExactDecimal as D;
use pauli_intent::market::passive::PassiveSnapshot;
use pauli_intent::passive_preview::{self as preview, Capture, Controls, MAX_WINDOW_MS, Source};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const FIXTURE_PORTFOLIO: &str = "11111111-1111-1111-1111-111111111111";

fn controls(portfolio: &str, budget: &str, offset: &str, ceiling: &str) -> Result<Controls> {
    if offset.is_empty() || !offset.bytes().all(|b| b.is_ascii_digit()) {
        return Err("offset must be an unsigned integer".into());
    }
    // Reject invalid operator controls before opening a credential file.
    pauli_intent::budget::OfflineBudget::from_usd(budget)?;
    pauli_coinbase::parse_increment(ceiling)?;
    pauli_intent::identity::ExecutionIdentity::new("preview-diagnostic", "spot", portfolio)?;
    let offset_bps = offset.parse()?;
    if offset_bps > 50 {
        return Err("offset exceeds 50 basis points".into());
    }
    Ok(Controls {
        portfolio_id: portfolio.into(),
        budget_usd: budget.into(),
        offset_bps,
        ceiling_usd: ceiling.into(),
    })
}

fn fixture(controls: Controls) -> Result<Capture> {
    let initial_market: PassiveSnapshot =
        serde_json::from_str(include_str!("../fixtures/btc-ioc.json"))?;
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

fn collect(
    public: &PublicClient,
    private: &ReadOnlyClient,
) -> Result<(PreflightContext, PassiveSnapshot)> {
    let observations = private.collect_snapshot(public, "BTC-USD")?;
    let product = observations.product.product.clone();
    let context = project_snapshot(observations)?.context;
    let book = public.get_top_of_book("BTC-USD")?;
    Ok((context, PassiveSnapshot { product, book }))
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
    let response = private.preview_passive_buy(candidate.request())?;
    let preview_finished_at_ms = now_millis()?;
    let (final_context, final_market) = collect(&public, &private)?;
    let finished_at_ms = now_millis()?;
    if timer.elapsed().as_millis() > u128::from(MAX_WINDOW_MS) {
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
    println!("PASSIVE PREVIEW DIAGNOSTIC PASSED ({:?})", capture.source);
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [mode, budget, offset, ceiling, output] if mode == "--offline" => {
            let path = Path::new(output);
            unused(path)?;
            publish(
                path,
                &fixture(controls(FIXTURE_PORTFOLIO, budget, offset, ceiling)?)?,
            )?;
        }
        [mode, portfolio, budget, offset, ceiling, output] if mode == "--view-only" => {
            let path = Path::new(output);
            unused(path)?;
            publish(path, &view(controls(portfolio, budget, offset, ceiling)?)?)?;
        }
        [mode, path] if mode == "--verify" => {
            println!("diagnostic_sha256={}", preview::verify(Path::new(path))?);
            println!("READ-ONLY DIAGNOSTIC REPLAY PASSED");
        }
        _ => {
            return Err("expected --offline BUDGET OFFSET_BPS CEILING NEW_PATH; \
            --view-only EXPECTED_PORTFOLIO BUDGET OFFSET_BPS CEILING NEW_PATH; \
            or --verify PATH"
                .into());
        }
    }
    println!("No risk approval, reservation, order submission or cancellation.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};

    fn capture() -> Capture {
        fixture(controls(FIXTURE_PORTFOLIO, "100", "12", "47000").unwrap()).unwrap()
    }

    #[test]
    fn exact_passive_request_and_isolation() {
        let c = capture();
        let r = preview::evaluate(&c).unwrap();
        assert_eq!(r["initial_plan"]["modeled_total_reserve_cents"], 9999);
        assert_eq!(r["initial_plan"]["quantity_lots"], 211260);
        assert_eq!(
            r["preview_request"],
            json!({
                "product_id": "BTC-USD",
                "side": "BUY",
                "retail_portfolio_id": FIXTURE_PORTFOLIO,
                "order_configuration": {"limit_limit_gtc": {
                    "base_size": "0.00211260", "limit_price": "46861.68", "post_only": true
                }}
            })
        );
        assert_eq!(r["risk_approved"], false);
        assert_eq!(r["trading_authorized"], false);
        assert_eq!(r["reservation_created"], false);
        assert_eq!(r["submission_requests"], 0);
        assert_eq!(r["signature_verified"], false);
        assert!(pauli_intent::budget::PilotBudget::from_usd("100").is_err());
        assert!(
            pauli_coinbase::authenticated::PreviewRequest::from_order_payload(
                r["preview_request"].clone()
            )
            .is_err()
        );
    }

    #[test]
    fn configurable_plans_and_ceiling() {
        for (budget, offset) in [("25", "5"), ("100", "12"), ("1000", "0")] {
            let c = fixture(controls(FIXTURE_PORTFOLIO, budget, offset, "47000").unwrap()).unwrap();
            assert!(preview::evaluate(&c).is_ok());
        }
        assert!(controls(FIXTURE_PORTFOLIO, "1000.01", "0", "47000").is_err());
        assert!(controls(FIXTURE_PORTFOLIO, "1", "51", "47000").is_err());
        assert!(fixture(controls(FIXTURE_PORTFOLIO, "100", "12", "46861.67").unwrap()).is_err());
    }

    #[test]
    fn refund_or_ambiguous_cost_refuses() {
        for value in ["0", "1", "100.01", "-1", "1e2"] {
            let mut c = capture();
            c.response.preview.order_total = Some(value.into());
            assert!(preview::evaluate(&c).is_err());
        }
        let mut c = capture();
        c.response.preview.commission_total = None;
        assert!(preview::evaluate(&c).is_err());
        let mut c = capture();
        c.response.preview.warning.push("warning".into());
        assert!(preview::evaluate(&c).is_err());
        let mut c = capture();
        c.response.base_size = Some("0.00211261".into());
        assert!(preview::evaluate(&c).is_err());
        let mut c = capture();
        c.response.est_average_filled_price = Some("46861.69".into());
        assert!(preview::evaluate(&c).is_err());
    }

    #[test]
    fn exact_fee_boundary() {
        let mut c = capture();
        let plan = preview::evaluate(&c).unwrap()["initial_plan"].clone();
        let gross = D::parse(plan["limit_notional_usd"].as_str().unwrap()).unwrap();
        let fee = gross.checked_mul(D::parse("0.01").unwrap()).unwrap();
        c.response.preview.commission_total = Some(fee.to_string());
        c.response.preview.order_total = Some(gross.checked_add(fee).unwrap().to_string());
        assert!(preview::evaluate(&c).is_ok());
        let above = fee
            .checked_add(D::parse("0.000000000000000001").unwrap())
            .unwrap();
        c.response.preview.commission_total = Some(above.to_string());
        c.response.preview.order_total = Some(gross.checked_add(above).unwrap().to_string());
        assert!(preview::evaluate(&c).is_err());
    }

    #[test]
    fn scope_cash_product_and_freshness_refusals() {
        let mut c = capture();
        c.initial_context.binding.can_trade = true;
        assert!(preview::evaluate(&c).is_err());
        let mut c = capture();
        c.final_context.balances[0].available = "99.98".into();
        assert!(preview::evaluate(&c).is_err());
        let mut c = capture();
        c.final_context.binding.portfolio_id = "wrong".into();
        assert!(preview::evaluate(&c).is_err());
        let mut c = capture();
        c.final_context.product.quote_max_size = "999".into();
        assert!(preview::evaluate(&c).is_err());
        let mut c = capture();
        c.final_context.product_observed_at = 0;
        assert!(preview::evaluate(&c).is_err());
        let mut c = capture();
        c.final_market.book.venue_time_ms = c.initial_market.book.venue_time_ms;
        assert!(preview::evaluate(&c).is_err());
        let mut c = capture();
        c.preview_finished_at_ms = 1249;
        assert!(preview::evaluate(&c).is_err());
    }

    #[test]
    fn unchanged_limit_or_refuse() {
        let mut c = capture();
        c.final_market.book.bid_price = "46918.99".into();
        c.final_market.book.ask_price = "46919.00".into();
        let r = preview::evaluate(&c).unwrap();
        assert_eq!(r["initial_plan"]["limit_usd"], "46861.68");
        assert_eq!(
            r["preview_request"]["order_configuration"]["limit_limit_gtc"]["limit_price"],
            "46861.68"
        );
        c.final_market.book.bid_price = "46916.99".into();
        c.final_market.book.ask_price = "46917.00".into();
        assert!(preview::evaluate(&c).is_err());
    }

    #[test]
    fn evidence_replay_no_overwrite_and_rehashed_tampering() {
        let path = std::env::temp_dir().join(format!(
            "pauli-passive-preview-test-{}-{}.json",
            std::process::id(),
            now_millis().unwrap()
        ));
        let c = capture();
        let hash = preview::save(&path, &c).unwrap();
        assert_eq!(preview::verify(&path).unwrap(), hash);
        assert!(preview::save(&path, &c).is_err());
        let mut v: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        v["record"]["trading_authorized"] = json!(true);
        v["sha256"] = json!(format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&v["record"]).unwrap())
        ));
        std::fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
        assert!(preview::verify(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn numeric_preview_decimals_are_not_rounded() {
        let r: PassivePreviewResponse = serde_json::from_str(
            r#"{"errs":[],"warning":[],"preview_id":"f","order_total":"1",
                "commission_total":"0","base_size":0.00211260000000000001}"#,
        )
        .unwrap();
        assert_eq!(r.base_size.as_deref(), Some("0.00211260000000000001"));
    }
}
