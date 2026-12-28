use super::*;
use pauli_coinbase::snapshots::{
    CollectedSnapshot, ObservedProduct, PortfolioPermissions, ScopedAccount,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn capture(kind: &str) -> Capture {
    fixture(controls(PORTFOLIO, kind, "0.001", "2", "46000").unwrap()).unwrap()
}

#[test]
fn typed_requests_and_full_proceeds() {
    for kind in ["passive", "ioc"] {
        let c = capture(kind);
        let r = preview::evaluate(&c).unwrap();
        let p = &r["initial_plan"];
        let config = if kind == "passive" {
            json!({"limit_limit_gtc": {"base_size": p["base_size"], "limit_price": p["limit_usd"], "post_only": true}})
        } else {
            json!({"sor_limit_ioc": {"base_size": p["base_size"], "limit_price": p["limit_usd"]}})
        };
        assert_eq!(
            r["preview_request"],
            json!({
                "product_id":"BTC-USD", "side":"SELL", "retail_portfolio_id":PORTFOLIO,
                "order_configuration":config
            })
        );
        assert_eq!(p["quantity_lots"], 100000);
        assert_eq!(p["available_whole_lots"], 150000);
        assert_eq!(p["remaining_available_whole_lots"], 50000);
        let e = &r["estimate"];
        let gross = if kind == "passive" {
            "46.92739"
        } else {
            "46.91799"
        };
        assert_eq!(e["estimated_gross_usd"], gross);
        assert_eq!(
            D::parse(e["estimated_net_usd"].as_str().unwrap())
                .unwrap()
                .checked_add(D::parse(e["estimated_commission_usd"].as_str().unwrap()).unwrap())
                .unwrap(),
            D::parse(gross).unwrap()
        );
        for field in [
            "venue_preview_verified",
            "settled_inventory_verified",
            "risk_approved",
            "reservation_created",
            "trading_authorized",
            "signature_verified",
        ] {
            assert_eq!(r[field], false);
        }
        assert_eq!(r["submission_requests"], 0);
    }
}

#[test]
fn refuse_out_of_scope_and_held_inventory() {
    for change in 0..11 {
        let mut c = capture("ioc");
        let o = &mut c.initial;
        let b = &mut o.context.balances;
        match change {
            0 => o.context.binding.can_trade = true,
            1 => o.context.binding.can_transfer = true,
            2 => o.context.binding.can_view = false,
            3 => b[0].currency = "USD".into(),
            4 => b[0].portfolio_id = ACCOUNT.into(),
            5 => b[0].held = "0.000000001".into(),
            6 => b[0].available = "0.000999999".into(),
            7 => b.push(b[0].clone()),
            8 => o.account_id.clear(),
            9 => o.context.product.base_max_size = "0.0009".into(),
            10 => o.context.product.quote_max_size = "46".into(),
            _ => unreachable!(),
        }
        assert!(preview::evaluate(&c).is_err(), "change {change}");
    }
    assert!(fixture(controls(PORTFOLIO, "passive", "0.00150001", "0", "46000").unwrap()).is_err());
    assert!(fixture(controls(PORTFOLIO, "passive", "0.001", "0", "47000").unwrap()).is_err());
    assert!(fixture(controls(PORTFOLIO, "ioc", "0.001", "0", "46918").unwrap()).is_err());
    assert!(controls(PORTFOLIO, "ioc", "0.001000001", "0", "46000").is_err());
    assert!(controls(PORTFOLIO, "ioc", "0.001", "0", "46000.001").is_err());
}

#[test]
fn refuse_changed_or_stale_observations() {
    for change in 0..12 {
        let mut c = capture("ioc");
        let o = &mut c.final_observation;
        match change {
            0 => o.context.balances[0].available = "0.00149".into(),
            1 => o.account_id = PORTFOLIO.into(),
            2 => o.market.book.bid_price = "46917.98".into(),
            3 => o.market.book.ask_price = "46918.01".into(),
            4 => o.context.product.auction_mode = true,
            5 => o.market.book.venue_time_ms = c.initial.market.book.venue_time_ms,
            6 => o.context.balances_observed_at = 1,
            7 => o.market.book.requested_at_ms = 1499,
            8 => c.final_collection_started_at_ms = 1399,
            9 => c.preview_finished_at_ms = 1249,
            10 => c.finished_at_ms = 18000,
            11 => c.preview_started_at_ms = 7000,
            _ => unreachable!(),
        }
        assert!(preview::evaluate(&c).is_err(), "change {change}");
    }
}

#[test]
fn reject_inconsistent_or_partial_estimates() {
    for change in 0..12 {
        let mut c = capture("ioc");
        let r = &mut c.response;
        match change {
            0 => r.preview.warning.push("warning".into()),
            1 => r.preview.errs.push("error".into()),
            2 => r.preview.preview_id = None,
            3 => r.base_size = Some("0.0004".into()),
            4 => r.quote_size = None,
            5 => r.preview.order_total = r.quote_size.clone(),
            6 => r.preview.commission_total = None,
            7 => r.est_average_filled_price = Some("46919".into()),
            8 => r.est_average_filled_price = Some("46000".into()),
            9 => r.preview.order_total = Some("1e2".into()),
            10 => r.quote_size = Some("-1".into()),
            11 => r.preview.order_total = Some("0".into()),
            _ => unreachable!(),
        }
        assert!(preview::evaluate(&c).is_err(), "change {change}");
    }
}

#[test]
fn fee_boundary_and_price_floor() {
    let mut c = capture("ioc");
    let r = &mut c.response;
    r.preview.commission_total = Some("0.4691799".into());
    r.preview.order_total = Some("46.4488101".into());
    assert!(preview::evaluate(&c).is_ok());
    c.response.preview.commission_total = Some("0.469179900000000001".into());
    c.response.preview.order_total = Some("46.448810099999999999".into());
    assert!(preview::evaluate(&c).is_err());
    let c = fixture(controls(PORTFOLIO, "ioc", "0.001", "12", "46917.98").unwrap()).unwrap();
    assert_eq!(
        preview::evaluate(&c).unwrap()["initial_plan"]["limit_usd"],
        "46917.98"
    );
}

#[test]
fn response_decimal_preservation() {
    let r: SellPreviewResponse = serde_json::from_str(
        r#"{"errs":[],"warning":[],
        "preview_id":"f","order_total":"1","commission_total":"0",
        "base_size":0.001000000000000001,"quote_size":46.917990000000000001,
        "est_average_filled_price":46917.99}"#,
    )
    .unwrap();
    assert_eq!(r.base_size.as_deref(), Some("0.001000000000000001"));
    assert_eq!(r.quote_size.as_deref(), Some("46.917990000000000001"));
    assert!(serde_json::from_str::<SellPreviewResponse>(r#"{"warning":[]}"#).is_err());
    assert!(
        serde_json::from_str::<SellPreviewResponse>(
            r#"{"errs":[],"warning":[],"base_size":false}"#
        )
        .is_err()
    );
}

#[test]
fn base_projection_preserves_buy_contract() {
    let make = |currency: &str, id: &str| -> ScopedAccount {
        serde_json::from_value(json!({"uuid":id,"retail_portfolio_id":PORTFOLIO,
            "currency":currency,"active":true,"ready":true,
            "available_balance":{"value":"0.0015","currency":currency},
            "hold":{"value":"0","currency":currency}}))
        .unwrap()
    };
    let snap = CollectedSnapshot {
        product_observed_at: 1,
        permissions_observed_at: 1,
        balances_observed_at: 1,
        product: serde_json::from_value::<ObservedProduct>(json!({
            "product_id":"BTC-USD","product_type":"SPOT","base_currency_id":"BTC",
            "quote_currency_id":"USD","base_increment":"0.00000001","price_increment":"0.01",
            "base_min_size":"0.00000001","base_max_size":"10","quote_min_size":"1",
            "quote_max_size":"100000","status":"online","is_disabled":false,
            "trading_disabled":false,"cancel_only":false,"limit_only":false,
            "post_only":false,"view_only":false,"auction_mode":false}))
        .unwrap(),
        permissions: PortfolioPermissions {
            can_view: true,
            can_trade: false,
            can_transfer: false,
            portfolio_uuid: PORTFOLIO.into(),
        },
        accounts: vec![make("BTC", ACCOUNT), make("USD", PORTFOLIO)],
    };
    let (projected, id) = project_base_snapshot(snap.clone()).unwrap();
    assert_eq!(id, ACCOUNT);
    assert_eq!(projected.context.balances[0].currency, "BTC");
    assert_eq!(
        pauli_intent::collection::project_snapshot(snap.clone())
            .unwrap()
            .context
            .balances[0]
            .currency,
        "USD"
    );
    let mut wrong = snap.clone();
    wrong.accounts[0].ready = false;
    assert!(project_base_snapshot(wrong).is_err());
    let mut wrong = snap.clone();
    wrong
        .accounts
        .push(make("BTC", "66666666-6666-6666-6666-666666666666"));
    assert!(project_base_snapshot(wrong).is_err());
    let mut wrong = snap;
    wrong.accounts.remove(0);
    assert!(project_base_snapshot(wrong).is_err());
}

#[test]
fn evidence_cannot_be_upgraded_to_authorization() {
    let path = std::env::temp_dir().join(format!(
        "pauli-sell-preview-{}-{}.json",
        std::process::id(),
        now_millis().unwrap()
    ));
    let c = capture("passive");
    let hash = preview::save(&path, &c).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(preview::verify(&path).unwrap(), hash);
    assert!(preview::save(&path, &c).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    let mut v: Value = serde_json::from_slice(&bytes).unwrap();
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
fn typed_preview_refuses_wrong_instrument_grid_and_scope() {
    use pauli_coinbase::authenticated::sell::{SellPreviewKind, SellPreviewRequest};
    use pauli_core::{PriceTicks, Quantity};
    let c = capture("ioc");
    let mut product = c.initial.market.product.clone();
    let spec = product.instrument_spec().unwrap();
    let qty = Quantity::new(100000).unwrap();
    let px = PriceTicks::new(4691799).unwrap();
    assert!(SellPreviewRequest::new(&spec, qty, px, "other", SellPreviewKind::Ioc).is_err());
    product.base_increment = "0.0000001".into();
    let spec = product.instrument_spec().unwrap();
    assert!(SellPreviewRequest::new(&spec, qty, px, PORTFOLIO, SellPreviewKind::Ioc).is_err());
    product.base_increment = "0.00000001".into();
    product.price_increment = "0.1".into();
    let spec = product.instrument_spec().unwrap();
    assert!(SellPreviewRequest::new(&spec, qty, px, PORTFOLIO, SellPreviewKind::Passive).is_err());
}
