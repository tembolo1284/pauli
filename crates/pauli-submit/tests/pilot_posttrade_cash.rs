//! Offline tests of the example's exact cash diagnostics.

#[path = "../examples/pilot_posttrade_support/cash.rs"]
mod cash;

use cash::{CashStatus, assess};
use serde_json::Value;

#[test]
fn fictional_cash_cases() {
    let cases: Vec<Value> = serde_json::from_str(
        include_str!("../fixtures/pilot-posttrade-cash.json"),
    )
    .unwrap();

    for case in cases {
        let report = assess(
            case["value"].as_str().unwrap(),
            case["fee"].as_str().unwrap(),
            case["cap"].as_u64(),
            case["terminal"].as_bool().unwrap(),
        )
        .unwrap();

        assert_eq!(
            serde_json::to_value(report.status).unwrap(),
            case["status"],
        );

        assert_eq!(
            report.recovered_value_plus_commission,
            case["total"].as_str().unwrap(),
        );
    }
}

#[test]
fn malformed_amounts_are_not_zero() {
    for invalid in [
        "",
        "-1",
        "+1",
        "1e-3",
        ".1",
        "1.",
        "1.2.3",
        "0.0000000000000000001",
        " 1",
        "NaN",
        "1844674407370955161600000",
    ] {
        assert!(
            assess(
                invalid,
                "0",
                Some(2500),
                true,
            )
            .is_err(),
            "{invalid}",
        );

        assert!(
            assess(
                "0",
                invalid,
                Some(2500),
                true,
            )
            .is_err(),
            "{invalid}",
        );
    }
}

#[test]
fn sum_overflow_fails_closed() {
    let large = "340282366920938463463";

    assert!(
        assess(
            large,
            large,
            Some(2500),
            true,
        )
        .is_err()
    );
}

#[test]
fn equivalent_decimal_spellings_normalize() {
    let report = assess(
        "00024.7500",
        "0.25000",
        Some(2500),
        true,
    )
    .unwrap();

    assert_eq!(
        report.status,
        CashStatus::WithinCap,
    );

    assert_eq!(
        report.recovered_value,
        "24.75",
    );

    assert_eq!(
        report.recovered_commission,
        "0.25",
    );
}
