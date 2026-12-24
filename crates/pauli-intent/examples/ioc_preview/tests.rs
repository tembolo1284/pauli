use super::*;

use pauli_coinbase::authenticated::{PreviewRequest, ioc::IocResponse};

use pauli_core::{NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce::*};

use pauli_intent::context::PreflightContext;

use serde_json::json;

fn snapshot() -> Snapshot {
    serde_json::from_str(include_str!("../../fixtures/btc-ioc.json")).unwrap()
}

#[test]
fn exact_preview_and_gtc_isolation() {
    let q = fixture().unwrap();

    let body = serde_json::to_value(q.order.preview_body()).unwrap();

    assert_eq!(
        body,
        json!({
            "product_id":"BTC-USD",
            "side":"BUY",
            "retail_portfolio_id":"11111111-1111-1111-1111-111111111111",
            "order_configuration":{
                "sor_limit_ioc":{
                    "base_size":"0.00052741",
                    "limit_price":"46927.38"
                }
            }
        })
    );

    let mut full = serde_json::to_value(&q.order).unwrap();

    assert!(PreviewRequest::from_order_payload(full.clone()).is_err());

    assert!(
        full.as_object_mut()
            .unwrap()
            .remove("client_order_id")
            .unwrap()
            .is_string()
    );

    assert_eq!(full, body);
}

#[test]
fn only_scoped_ioc_buys() {
    let spec = snapshot().product.instrument_spec().unwrap();

    let limit = OrderKind::Limit {
        price: PriceTicks::new(4692738).unwrap(),
    };

    let port = "11111111-1111-1111-1111-111111111111";

    let make = |side, kind, tif, post, portfolio: &str| {
        let order = NewOrder::new(
            ClientOrderId::new("test").unwrap(),
            spec.id().clone(),
            side,
            Quantity::new(52741).unwrap(),
            kind,
            tif,
        );

        IocPayload::new(&order, &spec, portfolio, post)
    };

    assert!(make(Side::Buy, limit, ImmediateOrCancel, false, port).is_ok());

    assert!(make(Side::Sell, limit, ImmediateOrCancel, false, port).is_err());

    assert!(make(Side::Buy, limit, GoodTillCancelled, false, port).is_err());

    assert!(make(Side::Buy, limit, ImmediateOrCancel, true, port).is_err());

    assert!(make(Side::Buy, limit, ImmediateOrCancel, false, "").is_err());

    assert!(make(Side::Buy, OrderKind::Market, ImmediateOrCancel, false, port,).is_err());
}

const RESPONSE: &str = r#"{
    "errs":[],
    "warning":[],
    "preview_id":"example",
    "base_size":0.00052741,
    "est_average_filled_price":"46918",
    "order_total":"24.8687474919",
    "commission_total":"0.1237251119"
}"#;

fn validate(text: &str) -> Result<(D, D)> {
    let response: IocResponse = serde_json::from_str(text)?;

    checks::cost(&fixture()?, &response)
}

#[test]
fn exact_decimals_and_bounds() {
    let (total, fee) = validate(RESPONSE).unwrap();

    assert_eq!(total.to_string(), "24.8687474919");
    assert_eq!(fee.to_string(), "0.1237251119");

    assert!(validate(&RESPONSE.replace("0.00052741", r#""0.0005274100""#)).is_ok());

    assert!(validate(&RESPONSE.replace("0.00052741", "0.00052741000000000001")).is_err());

    let max = D::parse(&u128::MAX.to_string()).unwrap();

    assert!(max.checked_add(D::parse("1").unwrap()).is_err());
}

#[test]
fn fee_boundary_at_the_limit() {
    let at_limit = RESPONSE
        .replace("46918", "46927.38")
        .replace("24.8687474919", "24.997469180658")
        .replace("0.1237251119", "0.247499694858");

    validate(&at_limit).unwrap();

    let above = at_limit
        .replace("0.247499694858", "0.247499694859")
        .replace("24.997469180658", "24.997469180659");

    assert!(validate(&above).is_err());
}

#[test]
fn reject_unclean_or_inconsistent_preview() {
    for (from, to) in [
        (r#""errs":[]"#, r#""errs":["ERR"]"#),
        (r#""warning":[]"#, r#""warning":["WARN"]"#),
        (r#""warning":[],"#, ""),
        ("example", " "),
        ("0.00052741", "null"),
        ("0.00052741", "0.00052742"),
        ("46918", "46927.39"),
        ("24.8687474919", "0"),
        ("24.8687474919", "25.01"),
        ("24.8687474919", "24.90"),
        ("0.1237251119", "0.25"),
        ("0.1237251119", "-0.1"),
    ] {
        assert!(
            validate(&RESPONSE.replace(from, to)).is_err(),
            "{from} -> {to}"
        );
    }
}

#[test]
fn no_silent_repricing() {
    let mut s = snapshot();

    let q = fixture().unwrap();

    let check = |s: &Snapshot| checks::market(s, &q, 1200, "46930");

    check(&s).unwrap();

    assert!(checks::market(&s, &q, 1200, "46919").is_err());

    assert!(checks::market(&s, &q, 7000, "46930").is_err());

    s.book.ask_price = "46927.39".into();

    assert!(check(&s).is_err());

    s.book.bid_price = "46916.99".into();
    s.book.ask_price = "46917".into();

    assert!(check(&s).is_err());
}

#[test]
fn require_fresh_scoped_view_only_cash() {
    let mut c: PreflightContext =
        serde_json::from_str(include_str!("../../fixtures/preflight.json")).unwrap();

    let q = fixture().unwrap();

    let check = |c: &PreflightContext| checks::account(c, &q, 1_000_000);

    assert!(check(&c).is_err());

    c.balances[0].available = "25".into();

    check(&c).unwrap();

    assert!(checks::account(&c, &q, 1_016_000).is_err());

    assert!(checks::account(&c, &q, 999_999).is_err());

    c.binding.can_trade = true;

    assert!(check(&c).is_err());

    c.binding.can_trade = false;

    c.binding.portfolio_id = "22222222-2222-2222-2222-222222222222".into();

    c.balances[0].portfolio_id = c.binding.portfolio_id.clone();

    assert!(check(&c).is_err());
}
