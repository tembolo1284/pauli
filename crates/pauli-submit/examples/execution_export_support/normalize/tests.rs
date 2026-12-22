use super::*;

use pauli_submit::plan::PlanMode;

use serde_json::json;

fn scope() -> Scope {
    Scope {
        mode: PlanMode::OfflineOnly,

        portfolio_id: "paper".into(),
        product_id: "BTC-USD".into(),

        client_order_id: "client".into(),
        venue_order_id: "order".into(),
    }
}

fn fill(
    entry: &str,
    trade: &str,
) -> Value {
    json!({
        "entry_id": entry,
        "trade_id": trade,

        "order_id": "order",

        "product_id": "BTC-USD",
        "side": "BUY",

        "retail_portfolio_id": "paper",
        "trade_type": "FILL",

        "size_in_quote": false,

        "price": "99.98",
        "size": "0.005",
        "commission": "0.001",

        "trade_time": "2026-12-01T12:00:00Z"
    })
}

#[test]
fn exact_totals_and_stable_entry_order() {
    let (rows, totals) = normalize(
        &scope(),
        vec![
            fill("b", "2"),
            fill("a", "1"),
        ],
        "99.99",
    )
    .unwrap();

    assert_eq!(
        rows[0].entry_id,
        "a",
    );

    assert_eq!(
        totals.execution_count,
        2,
    );

    assert_eq!(
        totals.filled_base,
        "0.01",
    );

    assert_eq!(
        totals.gross_quote,
        "0.9998",
    );

    assert_eq!(
        totals.commission_reported,
        "0.002",
    );

    assert!(
        rows[0].commission_currency.is_none()
    );

    assert_ne!(
        rows[0].execution_id,
        rows[1].execution_id,
    );
}

#[test]
fn zero_fill_is_valid_for_cancelled_source() {
    let (rows, totals) = normalize(
        &scope(),
        vec![],
        "99.99",
    )
    .unwrap();

    assert!(rows.is_empty());

    assert_eq!(
        totals.filled_base,
        "0",
    );
}

#[test]
fn bad_rows_are_refused() {
    for (field, value) in [
        ("price", json!("100")),
        ("size", json!("0")),
        ("commission", json!("-0.1")),
        ("order_id", json!("foreign")),
        ("size_in_quote", json!(true)),
        ("retail_portfolio_id", json!("other")),
    ] {
        let mut row = fill(
            "a",
            "1",
        );

        row[field] = value;

        assert!(
            normalize(
                &scope(),
                vec![row],
                "99.99",
            )
            .is_err(),
            "{field}",
        );
    }
}

#[test]
fn duplicate_entries_and_trades_are_refused() {
    assert!(
        normalize(
            &scope(),
            vec![
                fill("a", "1"),
                fill("a", "2"),
            ],
            "99.99",
        )
        .is_err()
    );

    assert!(
        normalize(
            &scope(),
            vec![
                fill("a", "1"),
                fill("b", "1"),
            ],
            "99.99",
        )
        .is_err()
    );
}

#[test]
fn mode_separates_execution_and_export_identity() {
    let mut other = scope();

    other.mode = PlanMode::SupervisedLive;

    assert_ne!(
        scope().execution_id("a").unwrap(),
        other.execution_id("a").unwrap(),
    );

    assert_ne!(
        scope().export_id().unwrap(),
        other.export_id().unwrap(),
    );
}
