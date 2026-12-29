//! Public top-of-book marks for a desk display.
//!
//! Marks come from the venue's public market data. No key is used and no
//! account is read. A mark is a reference price for display and risk
//! inputs. It is not an execution price and not permission to trade.

use std::collections::BTreeSet;

use pauli_coinbase::PublicClient;
use pauli_coinbase::book::TopOfBook;
use pauli_submit::now_millis;
use serde_json::{Value, json};

use super::amount::atoms;
use super::{Environment, FIXTURE_END_MS, Result, VENUE, count, envelope_as, hash, text};

pub const SCHEMA: &str = "pauli.desk-marks.v1";
pub const OUTPUT: &str = "pauli/coinbase-marks.json";

const SOURCE: &str = "public-top-of-book";
const QUOTE: &str = "USD";
const MAX_PRODUCTS: usize = 16;

/// One product's book, or the reason it could not be read.
pub type Reading = (String, std::result::Result<TopOfBook, String>);

/// A product is BASE-USD, with an upper-case base of at most 16 characters.
pub fn valid_product(value: &str) -> bool {
    value
        .strip_suffix(QUOTE)
        .and_then(|rest| rest.strip_suffix('-'))
        .is_some_and(|base| {
            !base.is_empty()
                && base.len() <= 16
                && base
                    .bytes()
                    .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
        })
}

/// Parse a comma-separated product list such as `BTC-USD,ETH-USD`.
/// The result is sorted. Duplicates and anything not quoted in USD are
/// refused.
pub fn products(list: &str) -> Result<Vec<String>> {
    let mut seen = BTreeSet::new();

    for product in list.split(',') {
        if !valid_product(product) {
            return Err("--marks takes products such as BTC-USD,ETH-USD".into());
        }

        if !seen.insert(product.to_owned()) {
            return Err("--marks names a product twice".into());
        }
    }

    if seen.len() > MAX_PRODUCTS {
        return Err("--marks takes at most 16 products".into());
    }

    Ok(seen.into_iter().collect())
}

/// One mark row. Prices are the venue's decimal text, unchanged.
fn mark(product: &str, book: &TopOfBook) -> std::result::Result<Value, String> {
    if book.product_id != product {
        return Err("book is for another product".to_owned());
    }

    let price = |value: &str| atoms(value).map_err(|_| "price is not a plain decimal".to_owned());
    let bid = price(&book.bid_price)?;
    let ask = price(&book.ask_price)?;

    if bid == 0 || ask == 0 {
        return Err("price is zero".to_owned());
    }

    if bid > ask {
        return Err("book is crossed".to_owned());
    }

    if book.venue_time_ms == 0
        || book.requested_at_ms == 0
        || book.received_at_ms < book.requested_at_ms
    {
        return Err("book has an invalid clock".to_owned());
    }

    Ok(json!({
        "product": product,
        "bid": book.bid_price,
        "ask": book.ask_price,
        "venue_time_ms": book.venue_time_ms,
        "requested_at_ms": book.requested_at_ms,
        "received_at_ms": book.received_at_ms,
    }))
}

fn sort_rows(rows: &mut [Value]) {
    rows.sort_by(|a, b| {
        let key = |row: &Value| row["product"].as_str().unwrap_or_default().to_owned();
        key(a).cmp(&key(b))
    });
}

/// Build the marks body. A product that could not be read is listed as
/// unavailable with its reason. It does not hide the other products.
pub fn body(
    environment: Environment,
    readings: &[Reading],
    start_ms: u64,
    end_ms: u64,
) -> Result<Value> {
    if readings.is_empty() || start_ms == 0 || end_ms < start_ms {
        return Err("invalid marks request or clock".into());
    }

    let mut marks = Vec::new();
    let mut unavailable = Vec::new();

    for (product, reading) in readings {
        if !valid_product(product) {
            return Err("invalid mark product".into());
        }

        let entry = match reading {
            Ok(book) => mark(product, book),
            Err(reason) => Err(reason.clone()),
        };

        match entry {
            Ok(value) => marks.push(value),
            Err(reason) => unavailable.push(json!({
                "product": product,
                "reason": reason,
            })),
        }
    }

    sort_rows(&mut marks);
    sort_rows(&mut unavailable);

    Ok(json!({
        "environment": environment.word(),
        "venue": VENUE,
        "source": SOURCE,
        "quote_currency": QUOTE,
        "observed_start_ms": start_ms,
        "observed_end_ms": end_ms,
        "marks": marks,
        "unavailable": unavailable,
        "accounting_posted": false,
        "trading_authorized": false,
    }))
}

/// Check a saved marks document. This establishes internal consistency
/// only, not provenance and not current prices.
pub fn check(document: &Value) -> Result<()> {
    if document["schema"] != SCHEMA {
        return Err("unsupported marks schema".into());
    }

    let body = &document["body"];

    if document["body_sha256"] != hash(body)? {
        return Err("marks checksum mismatch".into());
    }

    if !matches!(text(body, "environment")?, "live" | "fixture")
        || body["venue"] != VENUE
        || body["source"] != SOURCE
        || body["quote_currency"] != QUOTE
        || body["accounting_posted"] != false
        || body["trading_authorized"] != false
    {
        return Err("unexpected marks scope or authority".into());
    }

    let start = count(body, "observed_start_ms")?;
    let end = count(body, "observed_end_ms")?;

    if start == 0 || end < start {
        return Err("invalid marks clock".into());
    }

    let mut seen = BTreeSet::new();

    for entry in body["marks"].as_array().ok_or("missing marks")? {
        let product = text(entry, "product")?;
        let bid = atoms(text(entry, "bid")?)?;
        let ask = atoms(text(entry, "ask")?)?;
        let requested = count(entry, "requested_at_ms")?;

        if !valid_product(product)
            || !seen.insert(product.to_owned())
            || bid == 0
            || bid > ask
            || count(entry, "venue_time_ms")? == 0
            || requested == 0
            || count(entry, "received_at_ms")? < requested
        {
            return Err("inconsistent mark row".into());
        }
    }

    for entry in body["unavailable"]
        .as_array()
        .ok_or("missing unavailable")?
    {
        let product = text(entry, "product")?;

        if !valid_product(product)
            || !seen.insert(product.to_owned())
            || text(entry, "reason")?.is_empty()
        {
            return Err("inconsistent unavailable row".into());
        }
    }

    if seen.is_empty() || seen.len() > MAX_PRODUCTS {
        return Err("marks document names no product or too many".into());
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
        "{} marks, {} unavailable",
        rows("marks"),
        rows("unavailable")
    )
}

/// Read the public top of book for each product. One failed product never
/// stops the others.
pub fn observe(products: &[String]) -> Result<Value> {
    let public = PublicClient::new()?;
    let start_ms = now_millis()?;

    let readings: Vec<Reading> = products
        .iter()
        .map(|product| {
            let reading = public
                .get_top_of_book(product)
                .map_err(|error| error.to_string());
            (product.clone(), reading)
        })
        .collect();

    let end_ms = now_millis()?;

    seal(body(Environment::Live, &readings, start_ms, end_ms)?)
}

/// Fictional books for the offline fixture. Nothing here is Coinbase data.
fn fixture_readings() -> Vec<Reading> {
    let book = |product: &str, bid: &str, ask: &str, offset: u64| {
        let reading = TopOfBook {
            product_id: product.to_owned(),
            bid_price: bid.to_owned(),
            ask_price: ask.to_owned(),
            bid_size: "1".to_owned(),
            ask_size: "1".to_owned(),
            venue_time_ms: FIXTURE_END_MS + offset,
            requested_at_ms: FIXTURE_END_MS + offset + 10,
            received_at_ms: FIXTURE_END_MS + offset + 90,
        };
        (product.to_owned(), Ok(reading))
    };

    vec![
        book("BTC-USD", "100000.00", "100000.01", 100),
        book("ETH-USD", "4000.00", "4000.01", 200),
        book("SOL-USD", "200.00", "200.01", 300),
    ]
}

pub fn fixture_document() -> Result<Value> {
    seal(body(
        Environment::Fixture,
        &fixture_readings(),
        FIXTURE_END_MS + 100,
        FIXTURE_END_MS + 400,
    )?)
}

#[cfg(test)]
mod tests {
    use super::super::pretty;
    use super::*;

    const SAVED: &str = include_str!("../../fixtures/desk-marks-v1.json");

    fn fixture_body() -> Value {
        fixture_document().unwrap()["body"].clone()
    }

    #[test]
    fn fixture_is_byte_identical_to_the_saved_file() {
        let document = fixture_document().unwrap();

        assert_eq!(
            String::from_utf8(pretty(&document).unwrap()).unwrap(),
            SAVED
        );
        check(&serde_json::from_str(SAVED).unwrap()).unwrap();
        assert_eq!(summary(&document), "3 marks, 0 unavailable");
    }

    #[test]
    fn prices_are_the_venue_text_and_carry_all_three_clocks() {
        let body = fixture_body();
        let marks = body["marks"].as_array().unwrap();

        assert_eq!(body["environment"], "fixture");
        assert_eq!(body["source"], "public-top-of-book");
        assert_eq!(body["quote_currency"], "USD");
        assert_eq!(marks.len(), 3);
        assert_eq!(marks[0]["product"], "BTC-USD");
        assert_eq!(marks[0]["bid"], "100000.00");
        assert_eq!(marks[0]["ask"], "100000.01");
        assert_eq!(marks[0]["venue_time_ms"], FIXTURE_END_MS + 100);
        assert_eq!(marks[0]["requested_at_ms"], FIXTURE_END_MS + 110);
        assert_eq!(marks[0]["received_at_ms"], FIXTURE_END_MS + 190);
        assert_eq!(marks[2]["product"], "SOL-USD");
        assert_eq!(body["unavailable"], json!([]));

        // Sizes are not published. A mark is a price, not a quote to hit.
        assert!(!SAVED.contains("size"));
    }

    #[test]
    fn a_product_that_cannot_be_read_does_not_hide_the_others() {
        let mut readings = fixture_readings();
        readings[0].1 = Err("public book returned HTTP 503".to_owned());
        if let Ok(book) = &mut readings[1].1 {
            book.bid_price = "4000.02".to_owned();
        }

        let body = body(Environment::Live, &readings, 10, 20).unwrap();

        let marks = body["marks"].as_array().unwrap();
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0]["product"], "SOL-USD");

        let unavailable = body["unavailable"].as_array().unwrap();
        assert_eq!(unavailable.len(), 2);
        assert_eq!(unavailable[0]["product"], "BTC-USD");
        assert_eq!(unavailable[0]["reason"], "public book returned HTTP 503");
        assert_eq!(unavailable[1]["reason"], "book is crossed");

        check(&seal(body).unwrap()).unwrap();
    }

    #[test]
    fn unusable_books_are_reported_not_published() {
        let reason = |edit: fn(&mut TopOfBook)| {
            let mut readings = fixture_readings();
            if let Ok(book) = &mut readings[0].1 {
                edit(book);
            }
            let body = body(Environment::Live, &readings[..1], 10, 20).unwrap();
            assert_eq!(body["marks"], json!([]));
            body["unavailable"][0]["reason"]
                .as_str()
                .unwrap()
                .to_owned()
        };

        assert_eq!(
            reason(|book| book.product_id = "ETH-USD".into()),
            "book is for another product"
        );
        assert_eq!(
            reason(|book| book.ask_price = "1e5".into()),
            "price is not a plain decimal"
        );
        assert_eq!(reason(|book| book.bid_price = "0".into()), "price is zero");
        assert_eq!(
            reason(|book| book.received_at_ms = book.requested_at_ms - 1),
            "book has an invalid clock"
        );
        assert_eq!(
            reason(|book| book.venue_time_ms = 0),
            "book has an invalid clock"
        );
    }

    #[test]
    fn a_locked_book_is_a_valid_mark() {
        let mut readings = fixture_readings();
        if let Ok(book) = &mut readings[0].1 {
            book.ask_price = book.bid_price.clone();
        }

        let body = body(Environment::Live, &readings, 10, 20).unwrap();
        assert_eq!(body["marks"].as_array().unwrap().len(), 3);
        check(&seal(body).unwrap()).unwrap();
    }

    #[test]
    fn empty_requests_and_bad_clocks_are_refused() {
        let readings = fixture_readings();

        assert!(body(Environment::Live, &[], 10, 20).is_err());
        assert!(body(Environment::Live, &readings, 0, 20).is_err());
        assert!(body(Environment::Live, &readings, 20, 10).is_err());

        let foreign = vec![("BTC-EUR".to_owned(), Err("unused".to_owned()))];
        assert!(body(Environment::Live, &foreign, 10, 20).is_err());
    }

    #[test]
    fn changed_or_inconsistent_documents_fail_verification() {
        let mut edited = fixture_document().unwrap();
        edited["body"]["marks"][0]["ask"] = json!("1.00");
        assert!(check(&edited).is_err());

        // Re-sealing a crossed book still fails.
        assert!(check(&seal(edited["body"].clone()).unwrap()).is_err());

        let mut authority = fixture_body();
        authority["trading_authorized"] = json!(true);
        assert!(check(&seal(authority).unwrap()).is_err());

        let mut twice = fixture_body();
        let row = twice["marks"][0].clone();
        twice["marks"].as_array_mut().unwrap().push(row);
        assert!(check(&seal(twice).unwrap()).is_err());

        let mut both = fixture_body();
        both["unavailable"] = json!([{"product": "BTC-USD", "reason": "x"}]);
        assert!(check(&seal(both).unwrap()).is_err());

        let mut empty = fixture_body();
        empty["marks"] = json!([]);
        assert!(check(&seal(empty).unwrap()).is_err());

        let mut source = fixture_body();
        source["source"] = json!("authenticated");
        assert!(check(&seal(source).unwrap()).is_err());

        // An observation of balances is not a marks document.
        let balances = super::super::fixture_document().unwrap();
        assert!(check(&balances).is_err());
    }

    #[test]
    fn product_lists_are_strict_and_sorted() {
        assert_eq!(
            products("SOL-USD,BTC-USD,ETH-USD").unwrap(),
            ["BTC-USD", "ETH-USD", "SOL-USD"]
        );
        assert_eq!(products("BTC-USD").unwrap(), ["BTC-USD"]);

        for bad in [
            "",
            "BTC",
            "BTC-USD,",
            ",BTC-USD",
            "btc-usd",
            "BTC-EUR",
            "BTC-USDC",
            "-USD",
            "BTC-USD,BTC-USD",
            "BTC-USD ETH-USD",
            "BTC_USD",
            "ABCDEFGHIJKLMNOPQ-USD",
        ] {
            assert!(products(bad).is_err(), "{bad:?}");
        }

        let many: Vec<String> = (0..17).map(|index| format!("A{index}-USD")).collect();
        assert!(products(&many.join(",")).is_err());
        assert!(products(&many[..16].join(",")).is_ok());
    }
}
