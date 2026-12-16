use pauli_coinbase::authenticated::{OrderPreview, PreviewRequest};
use serde_json::{Value, json};

fn payload() -> Value {
    json!({
        "client_order_id": "client-1",
        "product_id": "BTC-USD",
        "side": "BUY",
        "retail_portfolio_id": "11111111-1111-1111-1111-111111111111",
        "order_configuration": {
            "limit_limit_gtc": {
                "base_size": "0.00010000",
                "limit_price": "90000.00",
                "post_only": true
            }
        }
    })
}

#[test]
fn preview_preserves_order_fields_and_removes_client_id() {
    let request = PreviewRequest::from_order_payload(payload()).unwrap();
    let value = serde_json::to_value(request).unwrap();

    assert!(value.get("client_order_id").is_none());
    assert_eq!(value["product_id"], "BTC-USD");
    assert_eq!(
        value["order_configuration"]["limit_limit_gtc"]["base_size"],
        "0.00010000"
    );
}

#[test]
fn unsupported_fields_are_rejected() {
    let mut payload = payload();
    payload["leverage"] = json!("2");

    assert!(PreviewRequest::from_order_payload(payload).is_err());
}

#[test]
fn invalid_decimal_values_are_rejected() {
    for value in ["0", "-1", "1e-8"] {
        let mut payload = payload();
        payload["order_configuration"]["limit_limit_gtc"]["base_size"] = json!(value);

        assert!(PreviewRequest::from_order_payload(payload).is_err());
    }
}

#[test]
fn missing_error_list_is_not_assumed_success() {
    assert!(
        serde_json::from_value::<OrderPreview>(json!({
            "preview_id": "preview-1",
            "warning": []
        }))
        .is_err()
    );
}

#[test]
fn fixture_responses_distinguish_clean_warning_and_rejection() {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/previews.json")).unwrap();

    let clean: OrderPreview = serde_json::from_value(fixture["clean"].clone()).unwrap();

    let warning: OrderPreview = serde_json::from_value(fixture["warning"].clone()).unwrap();

    let rejected: OrderPreview = serde_json::from_value(fixture["rejected"].clone()).unwrap();

    assert!(clean.has_clean_preview());
    assert!(!warning.has_clean_preview());
    assert!(!rejected.has_clean_preview());
}

#[test]
fn empty_preview_id_is_not_clean() {
    let response: OrderPreview = serde_json::from_value(json!({
        "preview_id": "",
        "errs": [],
        "warning": []
    }))
    .unwrap();

    assert!(!response.has_clean_preview());
}
