use pauli_coinbase::book::decode_top_of_book;
use serde_json::{Value, json};

fn response() -> Value {
    json!({
        "pricebook": {
            "product_id": "BTC-USD",
            "bids": [{"price": "100.00", "size": "1"}],
            "asks": [{"price": "100.01", "size": "2"}],
            "time": "1970-01-01T00:00:01Z"
        }
    })
}

fn decode(value: Value) -> bool {
    decode_top_of_book(
        &serde_json::to_vec(&value).unwrap(),
        "BTC-USD",
        1_000,
        1_100,
    )
    .is_ok()
}

#[test]
fn book_preserves_exact_prices_and_timestamps() {
    let book = decode_top_of_book(
        &serde_json::to_vec(&response()).unwrap(),
        "BTC-USD",
        1_000,
        1_100,
    )
    .unwrap();

    assert_eq!(book.bid_price, "100.00");
    assert_eq!(book.ask_price, "100.01");
    assert_eq!(book.venue_time_ms, 1_000);
    assert_eq!(book.requested_at_ms, 1_000);
    assert_eq!(book.received_at_ms, 1_100);
}

#[test]
fn missing_book_side_is_rejected() {
    let mut value = response();
    value["pricebook"]["asks"] = json!([]);

    assert!(!decode(value));
}

#[test]
fn wrong_product_is_rejected() {
    let mut value = response();
    value["pricebook"]["product_id"] = json!("ETH-USD");

    assert!(!decode(value));
}

#[test]
fn invalid_timestamp_and_zero_size_are_rejected() {
    let mut timestamp = response();
    timestamp["pricebook"]["time"] = json!("invalid");
    assert!(!decode(timestamp));

    let mut size = response();
    size["pricebook"]["bids"][0]["size"] = json!("0");
    assert!(!decode(size));
}

#[test]
fn local_clock_reversal_is_rejected() {
    assert!(
        decode_top_of_book(
            &serde_json::to_vec(&response()).unwrap(),
            "BTC-USD",
            1_100,
            1_000,
        )
        .is_err()
    );
}
