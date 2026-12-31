use super::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn cases() -> [(
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    u64,
    u64,
    Option<u64>,
); 4] {
    [
        ("passive-buy", "50", "8", "3550.00", 69945, 7076, Some(5000)),
        ("ioc-buy", "25", "3", "3550.00", 70024, 3534, Some(2500)),
        ("passive-sell", "0.004", "5", "3400.00", 70039, 2000, None),
        ("ioc-sell", "0.004", "3", "3400.00", 69981, 2000, None),
    ]
}
fn buy() -> Capture {
    fixture(controls(PORTFOLIO, "ioc-buy", "25", "3", "3550.00").unwrap()).unwrap()
}
fn sell() -> Capture {
    fixture(controls(PORTFOLIO, "ioc-sell", "0.004", "3", "3400.00").unwrap()).unwrap()
}

#[test]
fn four_exact_policies_and_restricted_request() {
    for (kind, amount, bps, bound, ticks, lots, reserve) in cases() {
        let c = fixture(controls(PORTFOLIO, kind, amount, bps, bound).unwrap()).unwrap();
        let r = preview::evaluate(&c).unwrap();
        let p = &r["initial_plan"];
        assert_eq!(p["limit_ticks"], ticks);
        assert_eq!(p["quantity_lots"], lots);
        assert_eq!(p["modeled_total_reserve_cents"], json!(reserve));
        assert_eq!(p, &r["final_plan"]);
        let request = &r["preview_request"];
        let mut config = json!({"base_size": p["base_size"], "limit_price": p["limit_usd"]});
        let field = if c.controls.kind.is_passive() {
            config["post_only"] = json!(true);
            "limit_limit_gtc"
        } else {
            "sor_limit_ioc"
        };
        assert_eq!(
            request,
            &json!({
                "product_id":"ETH-USD", "side":if c.controls.kind.is_buy() {"BUY"} else {"SELL"},
                "retail_portfolio_id":PORTFOLIO, "order_configuration":{field:config}
            })
        );
        assert_eq!(r["diagnostic_checks_passed"], true);
        for name in [
            "venue_preview_verified",
            "settled_inventory_verified",
            "signature_verified",
            "risk_approved",
            "reservation_created",
            "trading_authorized",
        ] {
            assert_eq!(r[name], false);
        }
        assert_eq!(r["submission_requests"], 0);
    }
}

#[test]
fn scope_cash_and_inventory_refusals() {
    for change in [
        |c: &mut Capture| c.initial.context.binding.can_trade = true,
        |c: &mut Capture| c.initial.context.binding.can_transfer = true,
        |c: &mut Capture| c.initial.context.binding.can_view = false,
        |c: &mut Capture| c.initial.context.binding.portfolio_id = ACCOUNT.into(),
        |c: &mut Capture| c.initial.account_id = "bad".into(),
        |c: &mut Capture| c.initial.context.balances[0].currency = "BTC".into(),
        |c: &mut Capture| c.initial.context.balances[0].held = "0.01".into(),
        |c: &mut Capture| c.initial.context.balances[0].available = "24.99".into(),
        |c: &mut Capture| c.initial.context.product.view_only = true,
        |c: &mut Capture| c.initial.context.product.auction_mode = true,
        |c: &mut Capture| c.initial.context.product.quote_max_size = "2".into(),
        |c: &mut Capture| c.initial.context.product.base_max_size = "0.000002".into(),
    ] {
        let mut c = buy();
        change(&mut c);
        assert!(preview::select(&c.controls, &c.initial, c.selected_at_ms).is_err());
    }
    let mut c = sell();
    c.initial.context.balances[0].available = "0.003999".into();
    assert!(preview::evaluate(&c).is_err());
    for size in ["0.004001", "0.010002", "0.000002"] {
        assert!(fixture(controls(PORTFOLIO, "ioc-sell", size, "3", "3400.00").unwrap()).is_err());
    }
    let mut c = buy();
    c.initial
        .context
        .balances
        .push(c.initial.context.balances[0].clone());
    assert!(preview::evaluate(&c).is_err());
}

#[test]
fn product_and_ioc_flags_fail_closed() {
    let mut c = buy();
    c.initial.market.product.product_id = "BTC-USD".into();
    assert!(preview::evaluate(&c).is_err());
    let mut c = buy();
    c.initial.market.product.post_only = true;
    c.initial.context.product.post_only = true;
    assert!(preview::evaluate(&c).is_err());
    let mut c = sell();
    c.initial.market.product.limit_only = true;
    c.initial.context.product.limit_only = true;
    assert!(preview::evaluate(&c).is_err());
    let mut c = buy();
    c.initial.market.product.price_increment = "0.01".into();
    assert!(preview::evaluate(&c).is_err());
}

#[test]
fn no_silent_reprice_or_changed_funding() {
    for change in [
        |c: &mut Capture| c.final_observation.market.book.bid_price = "3500.05".into(),
        |c: &mut Capture| c.final_observation.market.book.bid_size = "0.003004".into(),
        |c: &mut Capture| {
            c.final_observation.market.book.venue_time_ms = c.initial.market.book.venue_time_ms
        },
        |c: &mut Capture| c.final_observation.context.balances[0].available = "999".into(),
        |c: &mut Capture| c.final_observation.account_id = PORTFOLIO.into(),
        |c: &mut Capture| c.final_observation.context.balances_observed_at = 1,
        |c: &mut Capture| c.preview_started_at_ms = 8000,
        |c: &mut Capture| c.preview_finished_at_ms = 8000,
        |c: &mut Capture| c.finished_at_ms = 20_000,
        |c: &mut Capture| c.final_collection_started_at_ms = 1300,
    ] {
        let mut c = buy();
        change(&mut c);
        assert!(preview::evaluate(&c).is_err());
    }
}

#[test]
fn response_economics_must_reconcile() {
    for change in [
        |c: &mut Capture| c.response.errs.push("refused".into()),
        |c: &mut Capture| c.response.warning.push("ambiguous".into()),
        |c: &mut Capture| c.response.preview_id = Some(" ".into()),
        |c: &mut Capture| c.response.est_average_filled_price = Some("3550".into()),
        |c: &mut Capture| c.response.base_size = Some("0.000002".into()),
        |c: &mut Capture| c.response.order_total = Some("24".into()),
        |c: &mut Capture| c.response.commission_total = Some("0.5".into()),
        |c: &mut Capture| c.response.commission_total = Some("-0.1".into()),
        |c: &mut Capture| c.response.quote_size = Some("0".into()),
        |c: &mut Capture| c.response.order_total = None,
    ] {
        let mut c = buy();
        change(&mut c);
        assert!(preview::evaluate(&c).is_err());
    }
    let mut c = sell();
    c.response.quote_size = None;
    assert!(preview::evaluate(&c).is_err());
    let mut c = sell();
    c.response.order_total = c.response.quote_size.clone();
    assert!(preview::evaluate(&c).is_err());
    let mut c = buy();
    c.response.quote_size = None;
    assert!(preview::evaluate(&c).is_ok());
}

#[test]
fn exact_numeric_response_and_required_warning_fields() {
    let response: EthPreviewResponse = serde_json::from_str(
        r#"{
        "errs":[],"warning":[],"preview_id":"p","base_size":0.00000200,
        "quote_size":"0.123456789012345678","est_average_filled_price":3500.10,
        "commission_total":0.000000000000000123,"order_total":"0.1"
    }"#,
    )
    .unwrap();
    assert_eq!(response.base_size.as_deref(), Some("0.00000200"));
    assert_eq!(
        response.commission_total.as_deref(),
        Some("0.000000000000000123")
    );
    assert!(serde_json::from_str::<EthPreviewResponse>(r#"{"errs":[]}"#).is_err());
    assert!(
        serde_json::from_str::<EthPreviewResponse>(r#"{"errs":[],"warning":[],"base_size":-1}"#)
            .is_err()
    );
}

#[test]
fn durable_replay_refuses_overwrite_and_rehashed_authority() {
    let dir = std::env::temp_dir().join(format!("pauli-eth-preview-test-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let a = dir.join("a.json");
    let b = dir.join("b.json");
    let c = sell();
    let digest = preview::save(&a, &c).unwrap();
    assert_eq!(preview::load_verified(&a).unwrap().sha256(), digest);
    assert_eq!(preview::save(&b, &c).unwrap(), digest);
    let bytes = std::fs::read(&a).unwrap();
    assert_eq!(bytes, std::fs::read(&b).unwrap());
    assert!(preview::save(&a, &c).is_err());
    assert_eq!(std::fs::read(&a).unwrap(), bytes);
    let mut envelope: Value = serde_json::from_slice(&bytes).unwrap();
    envelope["record"]["trading_authorized"] = json!(true);
    envelope["sha256"] = json!(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&envelope["record"]).unwrap())
    ));
    std::fs::write(&b, serde_json::to_vec_pretty(&envelope).unwrap()).unwrap();
    assert!(preview::verify(&b).is_err());
    std::fs::write(&b, [bytes.as_slice(), b"\n"].concat()).unwrap();
    assert!(preview::verify(&b).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn independently_observed_eth_increment_not_fixture_default() {
    let mut c = buy();
    for o in [&mut c.initial, &mut c.final_observation] {
        o.market.product.base_increment = "0.000001".into();
        o.context.product.base_increment = "0.000001".into();
        o.market.product.price_increment = "0.01".into();
        o.context.product.price_increment = "0.01".into();
    }
    let p = preview::select(&c.controls, &c.initial, c.selected_at_ms).unwrap();
    assert_ne!(p.plan().quantity_lots, 3534);
    assert_eq!(p.plan().limit_ticks, 350120);
    let request = serde_json::to_value(p.request()).unwrap();
    assert_eq!(
        request["order_configuration"]["sor_limit_ioc"]["limit_price"],
        "3501.20"
    );
}

#[test]
fn quote_projection_requires_one_active_scoped_account() {
    use pauli_coinbase::snapshots::{
        CollectedSnapshot, ObservedProduct, PortfolioPermissions, ScopedAccount,
    };
    let c = buy();
    let mut observed = serde_json::to_value(&c.initial.market.product).unwrap();
    observed["base_max_size"] = json!("10");
    observed["quote_max_size"] = json!("1000000");
    observed["view_only"] = json!(false);
    observed["auction_mode"] = json!(false);
    let product: ObservedProduct = serde_json::from_value(observed).unwrap();
    let account: ScopedAccount = serde_json::from_value(json!({
        "uuid": ACCOUNT, "retail_portfolio_id":PORTFOLIO, "currency":"USD",
        "active":true,"ready":true,
        "available_balance":{"currency":"USD","value":"1000"},
        "hold":{"currency":"USD","value":"0"}
    }))
    .unwrap();
    let s = CollectedSnapshot {
        product_observed_at: 1,
        permissions_observed_at: 1,
        balances_observed_at: 1,
        product,
        permissions: PortfolioPermissions {
            can_view: true,
            can_trade: false,
            can_transfer: false,
            portfolio_uuid: PORTFOLIO.into(),
        },
        accounts: vec![account.clone()],
    };
    let (projected, id) = project_quote_snapshot(s.clone()).unwrap();
    assert_eq!(id, ACCOUNT);
    assert_eq!(projected.context.balances[0].available, "1000");
    let mut two = s.clone();
    let mut second = account.clone();
    second.uuid = PORTFOLIO.into();
    two.accounts.push(second);
    assert!(project_quote_snapshot(two).is_err());
    let mut bad = s.clone();
    bad.accounts[0].ready = false;
    assert!(project_quote_snapshot(bad).is_err());
    let mut wrong = s;
    wrong.accounts[0].retail_portfolio_id = ACCOUNT.into();
    assert!(project_quote_snapshot(wrong).is_err());
}
