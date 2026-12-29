//! Open orders and recent fills for a desk display.
//!
//! The read is the venue's order and fill history for named products, taken
//! with the same View-only key as the balances. It requests no preview,
//! submission or cancellation. The file is a display aid. It is not
//! evidence, not a reconciled execution state and not permission to trade.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use pauli_coinbase::authenticated::ReadOnlyClient;
use pauli_coinbase::history::{HistoricalFill, HistoricalOrder, History};
use pauli_submit::now_millis;
use serde_json::{Value, json};

use super::amount::atoms;
use super::marks::valid_product;
use super::{
    Environment, FIXTURE_END_MS, FIXTURE_PORTFOLIO, Result, VENUE, count, envelope_as, hash,
    hash_text, text, valid_hash,
};

pub const SCHEMA: &str = "pauli.desk-history.v1";
pub const OUTPUT: &str = "pauli/coinbase-history.json";

const MAX_PRODUCTS: usize = 8;
/// Fills older than this are counted, not listed.
const FILL_WINDOW_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// The most recent fills listed for one product.
const MAX_FILLS_PER_PRODUCT: usize = 100;
/// An order in one of these states is finished. Any other state, including
/// one this tool does not know, is listed as open.
const FINISHED: [&str; 4] = ["FILLED", "CANCELLED", "EXPIRED", "FAILED"];

/// One product's history, or the reason it could not be read.
pub type Reading = (String, std::result::Result<History, String>);

/// Parse a comma-separated product list such as `BTC-USD,ETH-USD`.
/// The result is sorted. Duplicates and anything not quoted in USD are
/// refused.
pub fn products(list: &str) -> Result<Vec<String>> {
    let mut seen = BTreeSet::new();

    for product in list.split(',') {
        if !valid_product(product) {
            return Err("--history takes products such as BTC-USD,ETH-USD".into());
        }

        if !seen.insert(product.to_owned()) {
            return Err("--history names a product twice".into());
        }
    }

    if seen.len() > MAX_PRODUCTS {
        return Err("--history takes at most 8 products".into());
    }

    Ok(seen.into_iter().collect())
}

fn leap(year: u64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in(year: u64, month: u64) -> u64 {
    match month {
        4 | 6 | 9 | 11 => 30,
        2 if leap(year) => 29,
        2 => 28,
        _ => 31,
    }
}

/// Days from 1970-01-01 to a valid calendar date in 1970 or later.
fn days_from_epoch(year: u64, month: u64, day: u64) -> u64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year / 400;
    let year_of_era = year - era * 400;
    let month_from_march = (month + 9) % 12;
    let day_of_year = (153 * month_from_march + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;

    era * 146_097 + day_of_era - 719_468
}

/// Unix milliseconds of a venue time such as `2026-12-26T15:58:00.125Z`.
/// Only UTC with a trailing `Z` is read. Digits past milliseconds are
/// dropped.
fn time_ms(value: &str) -> Option<u64> {
    let bytes = value.as_bytes();

    if !value.is_ascii() || !(20..=30).contains(&bytes.len()) || bytes[bytes.len() - 1] != b'Z' {
        return None;
    }

    if bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }

    let number = |from: usize, to: usize| -> Option<u64> {
        let part = &value[from..to];

        if part.bytes().all(|byte| byte.is_ascii_digit()) {
            part.parse().ok()
        } else {
            None
        }
    };

    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);

    let fraction = &value[19..value.len() - 1];
    let millis = match fraction.strip_prefix('.') {
        None if fraction.is_empty() => 0,
        Some(digits) if (1..=9).contains(&digits.len()) => {
            if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }

            format!("{digits:0<3}")[..3].parse::<u64>().ok()?
        }
        _ => return None,
    };

    if year < 1970
        || !(1..=12).contains(&month)
        || day == 0
        || day > days_in(year, month)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }

    let seconds = ((days_from_epoch(year, month, day) * 24 + hour) * 60 + minute) * 60 + second;

    Some(seconds * 1000 + millis)
}

fn valid_side(value: &str) -> bool {
    matches!(value, "BUY" | "SELL")
}

fn valid_status(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 40
        && value
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte == b'_')
}

fn decimal(value: &str, what: &str) -> std::result::Result<i128, String> {
    atoms(value).map_err(|_| format!("{what} is not a plain decimal"))
}

/// One open order row. The venue's identifiers appear only as hashes.
fn order_row(product: &str, order: &HistoricalOrder) -> std::result::Result<Value, String> {
    if !valid_side(&order.side) {
        return Err("order has an unknown side".to_owned());
    }

    decimal(&order.filled_size, "filled size")?;

    let mut row = json!({
        "product": product,
        "order_hash": hash_text(&order.order_id),
        "side": order.side,
        "status": order.status,
        "filled_size": order.filled_size,
    });

    if !order.client_order_id.is_empty() {
        row["client_order_hash"] = json!(hash_text(&order.client_order_id));
    }

    Ok(row)
}

/// One fill row with its time in Unix milliseconds. Amounts are the
/// venue's decimal text, unchanged. `size` is in quote currency when
/// `size_in_quote` is true.
fn fill_row(product: &str, fill: &HistoricalFill) -> std::result::Result<Value, String> {
    if !valid_side(&fill.side) {
        return Err("fill has an unknown side".to_owned());
    }

    if decimal(&fill.price, "fill price")? == 0 || decimal(&fill.size, "fill size")? == 0 {
        return Err("fill has a zero price or size".to_owned());
    }

    decimal(&fill.commission, "fill commission")?;

    let at = time_ms(&fill.trade_time).ok_or("fill has an unreadable trade time")?;

    Ok(json!({
        "product": product,
        "fill_hash": hash_text(&fill.entry_id),
        "order_hash": hash_text(&fill.order_id),
        "side": fill.side,
        "price": fill.price,
        "size": fill.size,
        "size_in_quote": fill.size_in_quote,
        "commission": fill.commission,
        "trade_time": fill.trade_time,
        "trade_time_ms": at,
    }))
}

/// Rows for one product: its count row, its open orders and its listed
/// fills. A product is taken whole or reported as unavailable.
fn product_rows(
    product: &str,
    history: &History,
    from_ms: u64,
) -> std::result::Result<(Value, Vec<Value>, Vec<Value>), String> {
    if history.product_id() != product {
        return Err("history is for another product".to_owned());
    }

    let mut orders_seen = 0_u64;
    let mut open = Vec::new();

    for order in history.orders() {
        orders_seen += 1;

        if !valid_status(&order.status) {
            return Err("order has an unreadable status".to_owned());
        }

        if !FINISHED.contains(&order.status.as_str()) {
            open.push(order_row(product, order)?);
        }
    }

    let mut fills_seen = 0_u64;
    let mut recent = Vec::new();

    for fill in history.fills() {
        fills_seen += 1;

        // Every fill is checked, also one too old to be listed.
        let row = fill_row(product, fill)?;

        if fill_key(&row).0 >= from_ms {
            recent.push(row);
        }
    }

    // Keep the most recent fills when there are more than the limit.
    recent.sort_by_key(fill_key);
    let skip = recent.len().saturating_sub(MAX_FILLS_PER_PRODUCT);
    let fills: Vec<Value> = recent.into_iter().skip(skip).collect();

    let counts = json!({
        "product": product,
        "orders_seen": orders_seen,
        "open_orders": open.len(),
        "fills_seen": fills_seen,
        "fills_listed": fills.len(),
    });

    Ok((counts, open, fills))
}

fn fill_key(row: &Value) -> (u64, String) {
    (
        row["trade_time_ms"].as_u64().unwrap_or_default(),
        row["fill_hash"].as_str().unwrap_or_default().to_owned(),
    )
}

fn order_key(row: &Value) -> (String, String) {
    (
        row["product"].as_str().unwrap_or_default().to_owned(),
        row["order_hash"].as_str().unwrap_or_default().to_owned(),
    )
}

/// Build the history body. A product that could not be read, or that
/// holds a row this tool cannot read, is listed as unavailable with its
/// reason. It does not hide the other products.
pub fn body(
    environment: Environment,
    portfolio_hash: &str,
    readings: &[Reading],
    start_ms: u64,
    end_ms: u64,
) -> Result<Value> {
    if readings.is_empty() || !valid_hash(portfolio_hash) || start_ms == 0 || end_ms < start_ms {
        return Err("invalid history request, identity or clock".into());
    }

    let from_ms = end_ms.saturating_sub(FILL_WINDOW_MS);

    let mut products = Vec::new();
    let mut open_orders = Vec::new();
    let mut fills = Vec::new();
    let mut unavailable = Vec::new();

    for (product, reading) in readings {
        if !valid_product(product) {
            return Err("invalid history product".into());
        }

        let rows = match reading {
            Ok(history) => product_rows(product, history, from_ms),
            Err(reason) => Err(reason.clone()),
        };

        match rows {
            Ok((counts, open, listed)) => {
                products.push(counts);
                open_orders.extend(open);
                fills.extend(listed);
            }
            Err(reason) => unavailable.push(json!({
                "product": product,
                "reason": reason,
            })),
        }
    }

    let by_product = |row: &Value| row["product"].as_str().unwrap_or_default().to_owned();
    products.sort_by_key(by_product);
    unavailable.sort_by_key(by_product);
    open_orders.sort_by_key(order_key);
    fills.sort_by_key(fill_key);

    Ok(json!({
        "environment": environment.word(),
        "venue": VENUE,
        "key_scope": "view-only",
        "portfolio_hash": portfolio_hash,
        "observed_start_ms": start_ms,
        "observed_end_ms": end_ms,
        "fills_from_ms": from_ms,
        "products": products,
        "open_orders": open_orders,
        "fills": fills,
        "unavailable": unavailable,
        "accounting_posted": false,
        "trading_authorized": false,
    }))
}

fn rows<'a>(body: &'a Value, field: &str) -> Result<&'a Vec<Value>> {
    body[field]
        .as_array()
        .ok_or_else(|| format!("missing {field}").into())
}

/// Check a saved history document. This establishes internal consistency
/// only, not provenance and not the venue's current orders.
pub fn check(document: &Value) -> Result<()> {
    if document["schema"] != SCHEMA {
        return Err("unsupported history schema".into());
    }

    let body = &document["body"];

    if document["body_sha256"] != hash(body)? {
        return Err("history checksum mismatch".into());
    }

    if !matches!(text(body, "environment")?, "live" | "fixture")
        || body["venue"] != VENUE
        || body["key_scope"] != "view-only"
        || !valid_hash(text(body, "portfolio_hash")?)
        || body["accounting_posted"] != false
        || body["trading_authorized"] != false
    {
        return Err("unexpected history scope or authority".into());
    }

    let start = count(body, "observed_start_ms")?;
    let end = count(body, "observed_end_ms")?;
    let from = count(body, "fills_from_ms")?;

    if start == 0 || end < start || from != end.saturating_sub(FILL_WINDOW_MS) {
        return Err("invalid history clock".into());
    }

    // What each listed product says it holds: open orders, then fills.
    let mut expected: BTreeMap<String, (u64, u64)> = BTreeMap::new();

    for entry in rows(body, "products")? {
        let product = text(entry, "product")?;
        let open = count(entry, "open_orders")?;
        let listed = count(entry, "fills_listed")?;

        if !valid_product(product)
            || open > count(entry, "orders_seen")?
            || listed > count(entry, "fills_seen")?
            || listed > MAX_FILLS_PER_PRODUCT as u64
            || expected
                .insert(product.to_owned(), (open, listed))
                .is_some()
        {
            return Err("inconsistent history product row".into());
        }
    }

    let mut named: BTreeSet<String> = expected.keys().cloned().collect();

    for entry in rows(body, "unavailable")? {
        let product = text(entry, "product")?;

        if !valid_product(product)
            || !named.insert(product.to_owned())
            || text(entry, "reason")?.is_empty()
        {
            return Err("inconsistent unavailable row".into());
        }
    }

    if named.is_empty() || named.len() > MAX_PRODUCTS {
        return Err("history document names no product or too many".into());
    }

    let mut found: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    let mut seen = BTreeSet::new();

    for entry in rows(body, "open_orders")? {
        let product = text(entry, "product")?;
        let status = text(entry, "status")?;
        let client = &entry["client_order_hash"];

        atoms(text(entry, "filled_size")?)?;

        if !expected.contains_key(product)
            || !valid_hash(text(entry, "order_hash")?)
            || !seen.insert(format!("order {}", text(entry, "order_hash")?))
            || !(client.is_null() || client.as_str().is_some_and(valid_hash))
            || !valid_side(text(entry, "side")?)
            || !valid_status(status)
            || FINISHED.contains(&status)
        {
            return Err("inconsistent open order row".into());
        }

        found.entry(product.to_owned()).or_default().0 += 1;
    }

    for entry in rows(body, "fills")? {
        let product = text(entry, "product")?;
        let at = count(entry, "trade_time_ms")?;

        atoms(text(entry, "commission")?)?;

        if !expected.contains_key(product)
            || !valid_hash(text(entry, "fill_hash")?)
            || !seen.insert(format!("fill {}", text(entry, "fill_hash")?))
            || !valid_hash(text(entry, "order_hash")?)
            || !valid_side(text(entry, "side")?)
            || atoms(text(entry, "price")?)? == 0
            || atoms(text(entry, "size")?)? == 0
            || !entry["size_in_quote"].is_boolean()
            || time_ms(text(entry, "trade_time")?) != Some(at)
            || at < from
        {
            return Err("inconsistent fill row".into());
        }

        found.entry(product.to_owned()).or_default().1 += 1;
    }

    for (product, counts) in &expected {
        if found.get(product).copied().unwrap_or_default() != *counts {
            return Err("history counts do not match the listed rows".into());
        }
    }

    Ok(())
}

fn seal(body: Value) -> Result<Value> {
    envelope_as(SCHEMA, body)
}

pub fn summary(document: &Value) -> String {
    let body = &document["body"];
    let rows = |field: &str| body[field].as_array().map_or(0, Vec::len);

    format!(
        "{} products, {} open orders, {} recent fills, {} unavailable",
        rows("products"),
        rows("open_orders"),
        rows("fills"),
        rows("unavailable")
    )
}

/// Read the order and fill history of each product with the View-only
/// key. One failed product never stops the others.
pub fn observe(credentials: &Path, portfolio_hash: &str, products: &[String]) -> Result<Value> {
    let client = ReadOnlyClient::from_env_file(credentials)?;
    let start_ms = now_millis()?;

    let readings: Vec<Reading> = products
        .iter()
        .map(|product| {
            let reading = client.history(product).map_err(|error| error.to_string());
            (product.clone(), reading)
        })
        .collect();

    let end_ms = now_millis()?;

    seal(body(
        Environment::Live,
        portfolio_hash,
        &readings,
        start_ms,
        end_ms,
    )?)
}

/// Fictional history for the offline fixture. Nothing here is Coinbase
/// data.
fn fixture_readings() -> Result<Vec<Reading>> {
    let order = |id: &str, product: &str, side: &str, status: &str, filled: &str| HistoricalOrder {
        order_id: format!("fixture-order-{id}"),
        client_order_id: format!("fixture-client-{id}"),
        product_id: product.to_owned(),
        side: side.to_owned(),
        status: status.to_owned(),
        filled_size: filled.to_owned(),
    };

    let fill = |id: &str, order: &str, product: &str, side: &str, amounts: [&str; 3], at: &str| {
        HistoricalFill {
            entry_id: format!("fixture-fill-{id}"),
            trade_id: format!("fixture-trade-{id}"),
            order_id: format!("fixture-order-{order}"),
            product_id: product.to_owned(),
            side: side.to_owned(),
            price: amounts[0].to_owned(),
            size: amounts[1].to_owned(),
            size_in_quote: false,
            commission: amounts[2].to_owned(),
            trade_time: at.to_owned(),
        }
    };

    let btc = History::from_records(
        "BTC-USD",
        vec![
            order("1", "BTC-USD", "BUY", "OPEN", "0.00100000"),
            order("2", "BTC-USD", "BUY", "FILLED", "0.00050000"),
            order("3", "BTC-USD", "SELL", "FILLED", "0.00020000"),
        ],
        vec![
            fill(
                "1",
                "1",
                "BTC-USD",
                "BUY",
                ["99950.00", "0.00100000", "0.59970000"],
                "2026-12-26T15:58:00.125Z",
            ),
            fill(
                "2",
                "2",
                "BTC-USD",
                "BUY",
                ["99000.00", "0.00050000", "0.29700000"],
                "2026-12-24T09:30:15Z",
            ),
            // Older than the window: counted, not listed.
            fill(
                "3",
                "3",
                "BTC-USD",
                "SELL",
                ["95000.00", "0.00020000", "0.11400000"],
                "2026-12-01T00:00:00.000Z",
            ),
        ],
    )?;

    let mut quote_sized = fill(
        "4",
        "4",
        "ETH-USD",
        "BUY",
        ["4000.00", "25.00", "0.15"],
        "2026-12-25T12:00:00.123456Z",
    );
    quote_sized.size_in_quote = true;

    let eth = History::from_records(
        "ETH-USD",
        vec![
            order("4", "ETH-USD", "BUY", "FILLED", "0.00625"),
            order("5", "ETH-USD", "SELL", "CANCELLED", "0"),
        ],
        vec![quote_sized],
    )?;

    let sol = History::from_records("SOL-USD", vec![], vec![])?;

    Ok(vec![
        ("BTC-USD".to_owned(), Ok(btc)),
        ("ETH-USD".to_owned(), Ok(eth)),
        ("SOL-USD".to_owned(), Ok(sol)),
    ])
}

pub fn fixture_document() -> Result<Value> {
    seal(body(
        Environment::Fixture,
        &hash_text(FIXTURE_PORTFOLIO),
        &fixture_readings()?,
        FIXTURE_END_MS + 500,
        FIXTURE_END_MS + 900,
    )?)
}

#[cfg(test)]
mod tests {
    use super::super::pretty;
    use super::*;

    const SAVED: &str = include_str!("../../fixtures/desk-history-v1.json");

    fn fixture_body() -> Value {
        fixture_document().unwrap()["body"].clone()
    }

    fn live_body(readings: &[Reading]) -> Value {
        let end = FIXTURE_END_MS + 900;
        body(
            Environment::Live,
            &hash_text(FIXTURE_PORTFOLIO),
            readings,
            end - 400,
            end,
        )
        .unwrap()
    }

    #[test]
    fn fixture_is_byte_identical_to_the_saved_file() {
        let document = fixture_document().unwrap();

        assert_eq!(
            String::from_utf8(pretty(&document).unwrap()).unwrap(),
            SAVED
        );
        check(&serde_json::from_str(SAVED).unwrap()).unwrap();
        assert_eq!(
            summary(&document),
            "3 products, 1 open orders, 3 recent fills, 0 unavailable"
        );
    }

    #[test]
    fn open_orders_and_recent_fills_are_listed_and_the_rest_is_counted() {
        let body = fixture_body();

        assert_eq!(body["environment"], "fixture");
        assert_eq!(body["key_scope"], "view-only");
        assert_eq!(body["fills_from_ms"], FIXTURE_END_MS + 900 - FILL_WINDOW_MS);
        assert_eq!(body["unavailable"], json!([]));

        let products = body["products"].as_array().unwrap();
        assert_eq!(products.len(), 3);
        assert_eq!(
            products[0],
            json!({
                "product": "BTC-USD",
                "orders_seen": 3,
                "open_orders": 1,
                "fills_seen": 3,
                "fills_listed": 2,
            })
        );
        assert_eq!(products[1]["product"], "ETH-USD");
        assert_eq!(products[1]["open_orders"], 0);
        assert_eq!(products[1]["fills_listed"], 1);
        assert_eq!(products[2]["product"], "SOL-USD");
        assert_eq!(products[2]["orders_seen"], 0);
        assert_eq!(products[2]["fills_seen"], 0);

        let open = body["open_orders"].as_array().unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0]["product"], "BTC-USD");
        assert_eq!(open[0]["side"], "BUY");
        assert_eq!(open[0]["status"], "OPEN");
        assert_eq!(open[0]["filled_size"], "0.00100000");

        // Fills are in time order, with the venue's text unchanged.
        let fills = body["fills"].as_array().unwrap();
        assert_eq!(fills.len(), 3);
        assert_eq!(fills[0]["trade_time"], "2026-12-24T09:30:15Z");
        assert_eq!(fills[0]["trade_time_ms"], 1_798_104_615_000_u64);
        assert_eq!(fills[1]["product"], "ETH-USD");
        assert_eq!(fills[1]["size_in_quote"], true);
        assert_eq!(fills[1]["size"], "25.00");
        assert_eq!(fills[1]["trade_time_ms"], 1_798_200_000_123_u64);
        assert_eq!(fills[2]["price"], "99950.00");
        assert_eq!(fills[2]["commission"], "0.59970000");
        assert_eq!(fills[2]["trade_time_ms"], FIXTURE_END_MS - 120_625);
        assert_eq!(fills[2]["order_hash"], open[0]["order_hash"]);
    }

    #[test]
    fn identifiers_appear_only_as_hashes() {
        assert!(!SAVED.contains("fixture-order"));
        assert!(!SAVED.contains("fixture-client"));
        assert!(!SAVED.contains("fixture-fill"));
        assert!(!SAVED.contains("fixture-trade"));
        assert!(!SAVED.contains(FIXTURE_PORTFOLIO));

        let body = fixture_body();
        assert_eq!(
            body["portfolio_hash"],
            hash_text(FIXTURE_PORTFOLIO).as_str()
        );
        assert_eq!(
            body["open_orders"][0]["order_hash"],
            hash_text("fixture-order-1").as_str()
        );
        assert_eq!(
            body["open_orders"][0]["client_order_hash"],
            hash_text("fixture-client-1").as_str()
        );
        assert_eq!(
            body["fills"][2]["fill_hash"],
            hash_text("fixture-fill-1").as_str()
        );
    }

    #[test]
    fn venue_times_are_read_strictly() {
        assert_eq!(time_ms("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(time_ms("1970-01-01T00:00:00.001Z"), Some(1));
        assert_eq!(time_ms("2000-02-29T12:00:00.5Z"), Some(951_825_600_500));
        assert_eq!(time_ms("2026-12-26T16:00:00.750Z"), Some(FIXTURE_END_MS));
        assert_eq!(
            time_ms("2026-12-26T16:00:00.750999999Z"),
            Some(FIXTURE_END_MS)
        );
        assert_eq!(time_ms("2024-12-31T23:59:59.999Z"), Some(1_735_689_599_999));

        for bad in [
            "",
            "2026-12-26",
            "2026-12-26T16:00:00",
            "2026-12-26 16:00:00Z",
            "2026-12-26T16:00:00+00:00",
            "2026-12-26T16:00:00.Z",
            "2026-12-26T16:00:00.1234567890Z",
            "2026-12-26T16:00:0xZ",
            "2026-13-01T00:00:00Z",
            "2026-02-29T00:00:00Z",
            "2026-04-31T00:00:00Z",
            "2026-12-00T00:00:00Z",
            "2026-12-26T24:00:00Z",
            "2026-12-26T16:60:00Z",
            "2026-12-26T16:00:60Z",
            "1969-12-31T23:59:59Z",
        ] {
            assert_eq!(time_ms(bad), None, "{bad}");
        }
    }

    #[test]
    fn an_unknown_order_state_is_listed_as_open() {
        let mut readings = fixture_readings().unwrap();
        let order = |id: &str, status: &str| HistoricalOrder {
            order_id: format!("order-{id}"),
            client_order_id: String::new(),
            product_id: "SOL-USD".to_owned(),
            side: "SELL".to_owned(),
            status: status.to_owned(),
            filled_size: "0".to_owned(),
        };
        readings[2].1 = Ok(History::from_records(
            "SOL-USD",
            vec![
                order("a", "PENDING"),
                order("b", "CANCEL_QUEUED"),
                order("c", "UNKNOWN_ORDER_STATUS"),
                order("d", "EXPIRED"),
                order("e", "FAILED"),
            ],
            vec![],
        )
        .unwrap());

        let body = live_body(&readings);
        check(&seal(body.clone()).unwrap()).unwrap();

        assert_eq!(body["products"][2]["orders_seen"], 5);
        assert_eq!(body["products"][2]["open_orders"], 3);

        let sol: Vec<&Value> = body["open_orders"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["product"] == "SOL-USD")
            .collect();
        assert_eq!(sol.len(), 3);

        // An order without a client identifier publishes no hash for it.
        assert!(sol.iter().all(|row| row["client_order_hash"].is_null()));
        assert!(sol.iter().all(|row| row.as_object().unwrap().len() == 5));
    }

    #[test]
    fn a_product_that_cannot_be_read_does_not_hide_the_others() {
        let mut readings = fixture_readings().unwrap();
        readings[0].1 = Err("history returned HTTP 503".to_owned());

        let bad_fill = HistoricalFill {
            entry_id: "entry".to_owned(),
            trade_id: "trade".to_owned(),
            order_id: "order".to_owned(),
            product_id: "SOL-USD".to_owned(),
            side: "BUY".to_owned(),
            price: "200.00".to_owned(),
            size: "1".to_owned(),
            size_in_quote: false,
            commission: "0.1".to_owned(),
            trade_time: "yesterday".to_owned(),
        };
        readings[2].1 = Ok(History::from_records("SOL-USD", vec![], vec![bad_fill]).unwrap());

        let body = live_body(&readings);
        check(&seal(body.clone()).unwrap()).unwrap();

        assert_eq!(body["products"].as_array().unwrap().len(), 1);
        assert_eq!(body["products"][0]["product"], "ETH-USD");
        assert_eq!(body["open_orders"], json!([]));
        assert_eq!(body["fills"].as_array().unwrap().len(), 1);

        let unavailable = body["unavailable"].as_array().unwrap();
        assert_eq!(unavailable.len(), 2);
        assert_eq!(unavailable[0]["product"], "BTC-USD");
        assert_eq!(unavailable[0]["reason"], "history returned HTTP 503");
        assert_eq!(unavailable[1]["product"], "SOL-USD");
        assert_eq!(
            unavailable[1]["reason"],
            "fill has an unreadable trade time"
        );
    }

    #[test]
    fn a_row_the_tool_cannot_read_makes_its_product_unavailable() {
        let reason = |edit: fn(&mut HistoricalOrder, &mut HistoricalFill)| {
            let mut order = HistoricalOrder {
                order_id: "order".to_owned(),
                client_order_id: "client".to_owned(),
                product_id: "SOL-USD".to_owned(),
                side: "BUY".to_owned(),
                status: "OPEN".to_owned(),
                filled_size: "1".to_owned(),
            };
            let mut fill = HistoricalFill {
                entry_id: "entry".to_owned(),
                trade_id: "trade".to_owned(),
                order_id: "order".to_owned(),
                product_id: "SOL-USD".to_owned(),
                side: "BUY".to_owned(),
                price: "200.00".to_owned(),
                size: "1".to_owned(),
                size_in_quote: false,
                commission: "0.1".to_owned(),
                trade_time: "2026-12-26T15:00:00Z".to_owned(),
            };
            edit(&mut order, &mut fill);

            let history = History::from_records("SOL-USD", vec![order], vec![fill]).unwrap();
            let body = live_body(&[("SOL-USD".to_owned(), Ok(history))]);
            check(&seal(body.clone()).unwrap()).unwrap();
            assert_eq!(body["products"], json!([]));
            body["unavailable"][0]["reason"]
                .as_str()
                .unwrap()
                .to_owned()
        };

        assert_eq!(
            reason(|order, _| order.side = "UNKNOWN_ORDER_SIDE".into()),
            "order has an unknown side"
        );
        assert_eq!(
            reason(|order, _| order.status = "open".into()),
            "order has an unreadable status"
        );
        assert_eq!(
            reason(|order, _| order.filled_size = "1e-3".into()),
            "filled size is not a plain decimal"
        );
        assert_eq!(
            reason(|_, fill| fill.side = "".into()),
            "fill has an unknown side"
        );
        assert_eq!(
            reason(|_, fill| fill.price = "-1".into()),
            "fill price is not a plain decimal"
        );
        assert_eq!(
            reason(|_, fill| fill.size = "0.0".into()),
            "fill has a zero price or size"
        );
        assert_eq!(
            reason(|_, fill| fill.commission = "".into()),
            "fill commission is not a plain decimal"
        );
        // A fill too old to be listed is still checked.
        assert_eq!(
            reason(|_, fill| {
                fill.trade_time = "2020-01-01T00:00:00Z".into();
                fill.price = "abc".into();
            }),
            "fill price is not a plain decimal"
        );
    }

    #[test]
    fn only_the_most_recent_fills_inside_the_window_are_listed() {
        let end = FIXTURE_END_MS + 900;
        let fill = |index: usize, at: String| HistoricalFill {
            entry_id: format!("entry-{index}"),
            trade_id: format!("trade-{index}"),
            order_id: "order".to_owned(),
            product_id: "SOL-USD".to_owned(),
            side: "SELL".to_owned(),
            price: "200.00".to_owned(),
            size: "1".to_owned(),
            size_in_quote: false,
            commission: "0".to_owned(),
            trade_time: at,
        };

        // 130 fills one minute apart on the last day, and 5 older ones.
        let mut fills: Vec<HistoricalFill> = (0..130)
            .map(|index| {
                fill(
                    index,
                    format!("2026-12-26T{:02}:{:02}:00Z", 10 + index / 60, index % 60),
                )
            })
            .collect();
        fills.extend(
            (0..5).map(|index| fill(200 + index, format!("2026-11-0{}T00:00:00Z", index + 1))),
        );

        let history = History::from_records("SOL-USD", vec![], fills).unwrap();
        let body = live_body(&[("SOL-USD".to_owned(), Ok(history))]);
        check(&seal(body.clone()).unwrap()).unwrap();

        assert_eq!(body["products"][0]["fills_seen"], 135);
        assert_eq!(body["products"][0]["fills_listed"], 100);

        let listed = body["fills"].as_array().unwrap();
        assert_eq!(listed.len(), MAX_FILLS_PER_PRODUCT);
        assert_eq!(listed[0]["trade_time"], "2026-12-26T10:30:00Z");
        assert_eq!(listed[99]["trade_time"], "2026-12-26T12:09:00Z");
        assert!(
            listed
                .iter()
                .all(|row| row["trade_time_ms"].as_u64().unwrap() >= end - FILL_WINDOW_MS)
        );
    }

    #[test]
    fn changed_or_inconsistent_documents_fail_verification() {
        let reseal = |edit: fn(&mut Value)| {
            let mut body = fixture_body();
            edit(&mut body);
            check(&seal(body).unwrap())
        };

        // A changed file fails on its checksum.
        let mut edited = fixture_document().unwrap();
        edited["body"]["fills"][0]["price"] = json!("1.00");
        assert!(check(&edited).is_err());

        assert!(reseal(|_| {}).is_ok());
        assert!(reseal(|body| body["trading_authorized"] = json!(true)).is_err());
        assert!(reseal(|body| body["key_scope"] = json!("trade")).is_err());
        assert!(reseal(|body| body["portfolio_hash"] = json!("abc")).is_err());
        assert!(reseal(|body| body["fills_from_ms"] = json!(1)).is_err());
        assert!(reseal(|body| body["observed_end_ms"] = json!(1)).is_err());

        // Counts must match the rows that are listed.
        assert!(reseal(|body| body["products"][0]["open_orders"] = json!(0)).is_err());
        assert!(reseal(|body| body["products"][0]["fills_listed"] = json!(3)).is_err());
        assert!(reseal(|body| body["products"][0]["fills_seen"] = json!(1)).is_err());
        assert!(
            reseal(|body| {
                body["fills"].as_array_mut().unwrap().remove(0);
            })
            .is_err()
        );

        // Rows must be readable, in the window and named once.
        assert!(reseal(|body| body["fills"][0]["side"] = json!("HOLD")).is_err());
        assert!(reseal(|body| body["fills"][0]["price"] = json!("0")).is_err());
        assert!(reseal(|body| body["fills"][0]["trade_time_ms"] = json!(5)).is_err());
        assert!(reseal(|body| body["fills"][0]["size_in_quote"] = json!("no")).is_err());
        assert!(
            reseal(|body| {
                let first = body["fills"][0]["fill_hash"].clone();
                body["fills"][1]["fill_hash"] = first;
            })
            .is_err()
        );
        assert!(reseal(|body| body["open_orders"][0]["status"] = json!("FILLED")).is_err());
        assert!(reseal(|body| body["open_orders"][0]["client_order_hash"] = json!("x")).is_err());
        assert!(reseal(|body| body["open_orders"][0]["product"] = json!("DOGE-USD")).is_err());

        // A product is listed or unavailable, never both, and never absent.
        assert!(
            reseal(|body| {
                body["unavailable"] = json!([{"product": "BTC-USD", "reason": "x"}]);
            })
            .is_err()
        );
        assert!(
            reseal(|body| {
                body["unavailable"] = json!([{"product": "DOGE-USD", "reason": ""}]);
            })
            .is_err()
        );
        assert!(
            reseal(|body| {
                body["products"] = json!([]);
                body["open_orders"] = json!([]);
                body["fills"] = json!([]);
            })
            .is_err()
        );
    }

    #[test]
    fn product_lists_are_strict_and_sorted() {
        assert_eq!(
            products("SOL-USD,BTC-USD").unwrap(),
            ["BTC-USD".to_owned(), "SOL-USD".to_owned()]
        );

        assert!(products("").is_err());
        assert!(products("btc-usd").is_err());
        assert!(products("BTC-EUR").is_err());
        assert!(products("BTC-USD,BTC-USD").is_err());
        assert!(products("BTC-USD, ETH-USD").is_err());

        let many: Vec<String> = (0..9).map(|index| format!("A{index}-USD")).collect();
        assert!(products(&many.join(",")).is_err());
        assert!(products(&many[..8].join(",")).is_ok());
    }

    #[test]
    fn requests_need_a_product_an_identity_and_a_clock() {
        let readings = fixture_readings().unwrap();
        let portfolio = hash_text(FIXTURE_PORTFOLIO);

        assert!(body(Environment::Live, &portfolio, &[], 10, 20).is_err());
        assert!(body(Environment::Live, "portfolio", &readings, 10, 20).is_err());
        assert!(body(Environment::Live, &portfolio, &readings, 0, 20).is_err());
        assert!(body(Environment::Live, &portfolio, &readings, 20, 10).is_err());

        // A reading filed under another product is unavailable, not shown.
        let swapped = vec![(
            "ETH-USD".to_owned(),
            Ok(History::from_records("BTC-USD", vec![], vec![]).unwrap()),
        )];
        let body = live_body(&swapped);
        assert_eq!(
            body["unavailable"][0]["reason"],
            "history is for another product"
        );
    }
}
