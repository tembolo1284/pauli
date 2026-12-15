use pauli_coinbase::{PublicProduct, parse_increment};
use pauli_core::{PriceTicks, Quantity};

fn product() -> PublicProduct {
    serde_json::from_str(
        r#"{
            "product_id": "BTC-USD",
            "product_type": "SPOT",
            "base_currency_id": "BTC",
            "quote_currency_id": "USD",
            "base_increment": "0.00000001",
            "price_increment": "0.01",
            "base_min_size": "0.00001000",
            "quote_min_size": "1",
            "status": "online",
            "trading_disabled": false,
            "is_disabled": false,
            "cancel_only": false,
            "limit_only": false,
            "post_only": false,
            "an_unknown_future_field": true
        }"#,
    )
    .unwrap()
}

#[test]
fn spot_product_converts_to_exact_internal_units() {
    let spec = product().instrument_spec().unwrap();

    assert_eq!(spec.id().as_str(), "CRYPTO:SPOT:BTC:USD");
    assert_eq!(spec.destination_symbol(), "BTC-USD");
    assert_eq!(spec.minimum_quantity().lots(), 1_000);

    assert_eq!(
        spec.format_quantity(Quantity::new(100_000).unwrap()),
        "0.00100000"
    );

    assert_eq!(
        spec.format_price(PriceTicks::new(9_000_000).unwrap()),
        "90000.00"
    );
}

#[test]
fn minimum_size_rounds_up_to_whole_lots() {
    let mut product = product();
    product.base_increment = "0.000003".to_owned();
    product.base_min_size = "0.000010".to_owned();

    let spec = product.instrument_spec().unwrap();

    assert_eq!(spec.minimum_quantity().lots(), 4);
    assert_eq!(spec.format_quantity(spec.minimum_quantity()), "0.000012");
}

#[test]
fn non_spot_product_is_rejected() {
    let mut product = product();
    product.product_type = "FUTURE".to_owned();

    assert!(product.instrument_spec().is_err());
}

#[test]
fn inconsistent_currency_mapping_is_rejected() {
    let mut product = product();
    product.base_currency_id = "ETH".to_owned();

    assert!(product.instrument_spec().is_err());
}

#[test]
fn decimal_parser_preserves_exact_values() {
    for (input, count, expected) in [
        ("0.00000001", 1, "0.00000001"),
        ("0.01", 123, "1.23"),
        ("0.25", 3, "0.75"),
        ("1", 10, "10"),
        ("0.000000000000000001", 1, "0.000000000000000001"),
    ] {
        assert_eq!(
            parse_increment(input).unwrap().format_count(count),
            expected
        );
    }
}

#[test]
fn invalid_decimals_are_rejected() {
    for value in [
        "",
        "0",
        "0.000",
        "-1",
        "+1",
        " 1",
        "1 ",
        ".1",
        "1.",
        "1.2.3",
        "1e-8",
        "NaN",
        "0.0000000000000000001",
        "18446744073709551616",
    ] {
        assert!(
            parse_increment(value).is_err(),
            "unexpectedly accepted {value:?}"
        );
    }
}

#[test]
fn missing_restriction_fields_are_not_assumed_false() {
    let mut value = serde_json::to_value(serde_json::json!({
        "product_id": "BTC-USD"
    }))
    .unwrap();

    value["product_type"] = serde_json::json!("SPOT");

    assert!(serde_json::from_value::<PublicProduct>(value).is_err());
}
