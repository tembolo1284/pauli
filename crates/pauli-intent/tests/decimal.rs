use std::cmp::Ordering;

use pauli_intent::decimal::ExactDecimal;

fn decimal(value: &str) -> ExactDecimal {
    ExactDecimal::parse(value).unwrap()
}

#[test]
fn equivalent_values_have_canonical_representation() {
    assert_eq!(decimal("1.00"), decimal("01"));
    assert_eq!(decimal("0.000"), decimal("0"));
    assert_eq!(decimal("0001.2300").to_string(), "1.23");
}

#[test]
fn multiplication_and_buffer_preserve_exact_value() {
    let notional = decimal("0.0001").checked_mul(decimal("90000")).unwrap();

    assert_eq!(notional.to_string(), "9");
    assert_eq!(notional.with_buffer(100).unwrap().to_string(), "9.09");
}

#[test]
fn comparisons_align_decimal_scales() {
    assert_eq!(
        decimal("0.009").compare(decimal("0.01")).unwrap(),
        Ordering::Less
    );

    assert_eq!(
        decimal("10").compare(decimal("9.999")).unwrap(),
        Ordering::Greater
    );

    assert_eq!(
        decimal("0").compare(decimal("0.00000001")).unwrap(),
        Ordering::Less
    );
}

#[test]
fn tiny_products_format_without_floating_point() {
    let result = decimal("0.000000000000000001")
        .checked_mul(decimal("0.000000000000000001"))
        .unwrap();

    assert_eq!(result.to_string(), "0.000000000000000000000000000000000001");
}

#[test]
fn invalid_inputs_are_rejected() {
    for value in [
        "",
        "-1",
        "+1",
        " 1",
        "1 ",
        ".1",
        "1.",
        "1e-8",
        "NaN",
        "1.2.3",
        "0.0000000000000000001",
    ] {
        assert!(
            ExactDecimal::parse(value).is_err(),
            "unexpectedly accepted {value:?}"
        );
    }
}

#[test]
fn arithmetic_overflow_is_rejected() {
    let maximum = ExactDecimal::parse(&u128::MAX.to_string()).unwrap();

    assert!(maximum.checked_mul(decimal("2")).is_err());
    assert!(maximum.with_buffer(1).is_err());
}
