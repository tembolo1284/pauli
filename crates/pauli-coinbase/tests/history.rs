use pauli_coinbase::history::{HistoricalFill, HistoricalOrder, History};
use serde::Deserialize;

#[derive(Deserialize)]
struct Fixture {
    orders: Vec<HistoricalOrder>,
    fills: Vec<HistoricalFill>,
}

fn fixture() -> Fixture {
    serde_json::from_str(include_str!("fixtures/history.json")).unwrap()
}

#[test]
fn fixture_produces_expected_summary() {
    let fixture = fixture();

    let history = History::from_records("BTC-USD", fixture.orders, fixture.fills).unwrap();

    let summary = history.summary();

    assert_eq!(history.product_id(), "BTC-USD");
    assert_eq!(summary.unique_orders, 2);
    assert_eq!(summary.unique_fills, 1);
    assert_eq!(summary.fills_without_returned_order, 0);
    assert_eq!(summary.orders_by_status["FILLED"], 1);
    assert_eq!(summary.orders_by_status["CANCELLED"], 1);
}

#[test]
fn identical_repeated_records_are_counted_once() {
    let mut fixture = fixture();

    fixture.orders.push(fixture.orders[0].clone());
    fixture.fills.push(fixture.fills[0].clone());

    let summary = History::from_records("BTC-USD", fixture.orders, fixture.fills)
        .unwrap()
        .summary();

    assert_eq!(summary.unique_orders, 2);
    assert_eq!(summary.unique_fills, 1);
    assert_eq!(summary.duplicate_orders, 1);
    assert_eq!(summary.duplicate_fills, 1);
}

#[test]
fn changed_order_observation_fails_report() {
    let mut fixture = fixture();
    let mut conflicting = fixture.orders[0].clone();
    conflicting.status = "OPEN".to_owned();
    fixture.orders.push(conflicting);

    assert!(History::from_records("BTC-USD", fixture.orders, fixture.fills).is_err());
}

#[test]
fn conflicting_fill_is_rejected() {
    let mut fixture = fixture();
    let mut conflicting = fixture.fills[0].clone();
    conflicting.price = "90001.00".to_owned();
    fixture.fills.push(conflicting);

    assert!(History::from_records("BTC-USD", fixture.orders, fixture.fills).is_err());
}

#[test]
fn fill_without_returned_order_is_reported() {
    let fixture = fixture();

    let summary = History::from_records("BTC-USD", vec![], fixture.fills)
        .unwrap()
        .summary();

    assert_eq!(summary.fills_without_returned_order, 1);
}

#[test]
fn unexpected_product_is_rejected() {
    let mut fixture = fixture();
    fixture.fills[0].product_id = "ETH-USD".to_owned();

    assert!(History::from_records("BTC-USD", fixture.orders, fixture.fills).is_err());
}

#[test]
fn quote_sized_fill_remains_explicit() {
    let mut fixture = fixture();
    fixture.fills[0].size_in_quote = true;
    fixture.fills[0].size = "90.00".to_owned();

    let history = History::from_records("BTC-USD", fixture.orders, fixture.fills).unwrap();

    assert_eq!(history.summary().quote_sized_fills, 1);
    assert_eq!(history.fills().next().unwrap().size, "90.00");
}

#[test]
fn empty_history_is_valid() {
    let summary = History::from_records("BTC-USD", vec![], vec![])
        .unwrap()
        .summary();

    assert_eq!(summary.unique_orders, 0);
    assert_eq!(summary.unique_fills, 0);
}

#[test]
fn missing_execution_identity_is_rejected() {
    let mut fixture = fixture();
    fixture.fills[0].entry_id.clear();

    assert!(History::from_records("BTC-USD", fixture.orders, fixture.fills).is_err());
}
