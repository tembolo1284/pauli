use super::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn capture() -> Capture {
    fixture(controls(FIXTURE_PORTFOLIO, "100", "12", "47000").unwrap()).unwrap()
}

#[test]
fn exact_ioc_request_and_isolation() {
    let c = capture();
    let r = preview::evaluate(&c).unwrap();
    assert_eq!(r["initial_plan"]["modeled_total_reserve_cents"], 9999);
    assert_eq!(r["initial_plan"]["quantity_lots"], 210753);
    assert_eq!(
        r["preview_request"],
        json!({
            "product_id": "BTC-USD",
            "side": "BUY",
            "retail_portfolio_id": FIXTURE_PORTFOLIO,
            "order_configuration": {"sor_limit_ioc": {
                "base_size": "0.00210753", "limit_price": "46974.30"
            }}
        })
    );
    assert_eq!(r["venue_preview_verified"], false);
    assert_eq!(r["preview_response_checks_passed"], true);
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
    for (budget, slippage) in [("25", "5"), ("100", "12"), ("1000", "0")] {
        let c = fixture(controls(FIXTURE_PORTFOLIO, budget, slippage, "47000").unwrap()).unwrap();
        assert!(preview::evaluate(&c).is_ok());
    }
    assert!(controls(FIXTURE_PORTFOLIO, "1000.01", "0", "47000").is_err());
    assert!(controls(FIXTURE_PORTFOLIO, "1", "51", "47000").is_err());
    assert!(fixture(controls(FIXTURE_PORTFOLIO, "100", "12", "46917.99").unwrap()).is_err());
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
    c.response.base_size = Some("0.00210754".into());
    assert!(preview::evaluate(&c).is_err());
    let mut c = capture();
    c.response.est_average_filled_price = Some("46974.31".into());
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
    c.final_collection_started_at_ms = 1399;
    assert!(preview::evaluate(&c).is_err());
    let mut c = capture();
    c.preview_finished_at_ms = 1249;
    assert!(preview::evaluate(&c).is_err());
}

#[test]
fn unchanged_book_or_refuse_even_when_ceiling_binds() {
    let c = fixture(controls(FIXTURE_PORTFOLIO, "100", "12", "46920").unwrap()).unwrap();
    let mut c = c;
    assert_eq!(
        preview::evaluate(&c).unwrap()["initial_plan"]["limit_usd"],
        "46920.00"
    );
    c.final_market.book.bid_size = "0.002".into();
    assert!(preview::evaluate(&c).is_ok());
    c.final_market.book.bid_price = "46918.99".into();
    c.final_market.book.ask_price = "46919.00".into();
    assert!(preview::evaluate(&c).is_err());
    c.final_market.book.bid_price = "46917.98".into();
    c.final_market.book.ask_price = "46918.00".into();
    assert!(preview::evaluate(&c).is_err());
}

#[test]
fn coherent_estimate_below_limit_and_missing_price() {
    let mut c = capture();
    let plan = preview::evaluate(&c).unwrap()["initial_plan"].clone();
    let size = D::parse(plan["base_size"].as_str().unwrap()).unwrap();
    let price = D::parse("46918").unwrap();
    let fee = D::parse("0.49").unwrap();
    c.response.est_average_filled_price = Some(price.to_string());
    c.response.preview.commission_total = Some(fee.to_string());
    let total = size.checked_mul(price).unwrap().checked_add(fee).unwrap();
    c.response.preview.order_total = Some(total.to_string());
    assert!(preview::evaluate(&c).is_ok());
    c.response.preview.order_total = Some("1".into());
    assert!(preview::evaluate(&c).is_err());
    c.response.preview.order_total = Some(total.to_string());
    c.response.est_average_filled_price = None;
    assert!(preview::evaluate(&c).is_err());
}

#[test]
fn evidence_replay_no_overwrite_and_rehashed_tampering() {
    let path = std::env::temp_dir().join(format!(
        "pauli-ioc-preview-test-{}-{}.json",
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
    let r: IocResponse = serde_json::from_str(
        r#"{"errs":[],"warning":[],"preview_id":"f","order_total":"1",
            "commission_total":"0","base_size":0.002107530000000001}"#,
    )
    .unwrap();
    assert_eq!(r.base_size.as_deref(), Some("0.002107530000000001"));
}
