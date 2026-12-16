//! Public top-of-book observations.
//!
//! Retains destination time and local request/receipt times.
//! Freshness and price-policy checks belong to the intent layer.

use std::io::Read;
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::DateTime;
use serde::{Deserialize, Serialize};

use crate::{
    CoinbaseError, MAX_RESPONSE_BYTES, PublicClient, parse_increment, validate_product_id,
};

const BOOK_URL: &str = "https://api.coinbase.com/api/v3/brokerage/market/product_book";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopOfBook {
    pub product_id: String,
    pub bid_price: String,
    pub ask_price: String,
    pub bid_size: String,
    pub ask_size: String,

    pub venue_time_ms: u64,
    pub requested_at_ms: u64,
    pub received_at_ms: u64,
}

#[derive(Deserialize)]
struct BookResponse {
    pricebook: PriceBook,
}

#[derive(Deserialize)]
struct PriceBook {
    product_id: String,
    bids: Vec<Level>,
    asks: Vec<Level>,
    time: String,
}

#[derive(Deserialize)]
struct Level {
    price: String,
    size: String,
}

impl PublicClient {
    pub fn get_top_of_book(&self, product_id: &str) -> Result<TopOfBook, CoinbaseError> {
        validate_product_id(product_id)?;

        let requested_at_ms = now_millis()?;

        let response = self
            .http
            .get(BOOK_URL)
            .query(&[("product_id", product_id), ("limit", "1")])
            .header("Accept", "application/json")
            .header("Cache-Control", "no-cache")
            .send()
            .map_err(|_| failure("public book request failed"))?;

        if !response.status().is_success() {
            return Err(failure(format!(
                "public book returned HTTP {}",
                response.status().as_u16()
            )));
        }

        let mut body = Vec::new();

        response
            .take((MAX_RESPONSE_BYTES + 1) as u64)
            .read_to_end(&mut body)
            .map_err(|_| failure("cannot read public book response"))?;

        if body.len() > MAX_RESPONSE_BYTES {
            return Err(failure("public book response exceeds size limit"));
        }

        decode_top_of_book(&body, product_id, requested_at_ms, now_millis()?)
    }
}

pub fn decode_top_of_book(
    bytes: &[u8],
    expected_product: &str,
    requested_at_ms: u64,
    received_at_ms: u64,
) -> Result<TopOfBook, CoinbaseError> {
    validate_product_id(expected_product)?;

    if bytes.len() > MAX_RESPONSE_BYTES {
        return Err(failure("public book response exceeds size limit"));
    }

    if received_at_ms < requested_at_ms {
        return Err(failure("local clock moved backward during book request"));
    }

    let response: BookResponse =
        serde_json::from_slice(bytes).map_err(|_| failure("invalid public book schema"))?;

    let book = response.pricebook;

    if book.product_id != expected_product {
        return Err(failure("public book product mismatch"));
    }

    if book.bids.len() != 1 || book.asks.len() != 1 {
        return Err(failure("expected one nonempty level on each book side"));
    }

    let bid = book.bids.into_iter().next().expect("validated bid");
    let ask = book.asks.into_iter().next().expect("validated ask");

    for value in [&bid.price, &ask.price, &bid.size, &ask.size] {
        parse_increment(value).map_err(|_| failure("book contains an invalid positive decimal"))?;
    }

    let timestamp = DateTime::parse_from_rfc3339(&book.time)
        .map_err(|_| failure("invalid destination book timestamp"))?;

    let venue_time_ms = u64::try_from(timestamp.timestamp_millis())
        .map_err(|_| failure("destination book timestamp is before Unix epoch"))?;

    Ok(TopOfBook {
        product_id: book.product_id,
        bid_price: bid.price,
        ask_price: ask.price,
        bid_size: bid.size,
        ask_size: ask.size,
        venue_time_ms,
        requested_at_ms,
        received_at_ms,
    })
}

pub fn now_millis() -> Result<u64, CoinbaseError> {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| failure("system clock is before Unix epoch"))?;

    u64::try_from(duration.as_millis())
        .map_err(|_| failure("system timestamp exceeds supported range"))
}

fn failure(message: impl Into<String>) -> CoinbaseError {
    CoinbaseError::new(message)
}
