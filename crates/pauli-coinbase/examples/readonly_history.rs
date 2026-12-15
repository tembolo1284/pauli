//! Read-only order and fill history summary.
//!
//! Run from the repository root:
//! cargo run -p pauli-coinbase --example readonly_history -- \
//!     .env_dev BTC-USD

use std::error::Error;
use std::path::PathBuf;

use pauli_coinbase::authenticated::ReadOnlyClient;

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args_os().skip(1);

    let path = arguments
        .next()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".env_dev"));

    let product_id = match arguments.next() {
        Some(value) => value
            .into_string()
            .map_err(|_| "product identifier must be valid UTF-8")?,
        None => "BTC-USD".to_owned(),
    };

    if arguments.next().is_some() {
        return Err("expected credential path and optional product ID".into());
    }

    let client = ReadOnlyClient::from_env_file(path)?;
    let history = client.history(&product_id)?;
    let summary = history.summary();

    println!("Read-only Coinbase history");
    println!("Product: {}", history.product_id());
    println!("Unique orders: {}", summary.unique_orders);
    println!("Unique fills: {}", summary.unique_fills);
    println!("Repeated order observations: {}", summary.duplicate_orders);
    println!("Repeated fill observations: {}", summary.duplicate_fills);

    println!(
        "Fills without a returned order: {}",
        summary.fills_without_returned_order,
    );

    println!("Quote-sized fills: {}", summary.quote_sized_fills);

    for (status, count) in summary.orders_by_status {
        println!("Order status {status}: {count}");
    }

    println!(
        "History observation complete; no orders submitted or local \
         journal changes made."
    );

    Ok(())
}
