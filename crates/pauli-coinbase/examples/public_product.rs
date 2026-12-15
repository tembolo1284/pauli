//! Fetch public Coinbase spot product metadata.
//!
//! Usage:
//! cargo run -p pauli-coinbase --example public_product -- BTC-USD
//!
//! No API keys are loaded and no orders are submitted.

use std::error::Error;

use pauli_coinbase::PublicClient;

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args().skip(1);
    let product_id = arguments.next().unwrap_or_else(|| "BTC-USD".to_owned());

    if arguments.next().is_some() {
        return Err("expected at most one product identifier".into());
    }

    let client = PublicClient::new()?;
    let product = client.get_product(&product_id)?;
    let spec = product.instrument_spec()?;

    println!("Connected to Coinbase public API");
    println!("Product: {}", product.product_id);
    println!("Type: {}", product.product_type);
    println!("Status: {}", product.status);
    println!("Internal instrument: {}", spec.id());

    println!(
        "One quantity lot: {} {}",
        spec.quantity_increment().format_count(1),
        product.base_currency_id,
    );

    println!(
        "One price tick: {} {}",
        spec.price_increment().format_count(1),
        product.quote_currency_id,
    );

    println!(
        "Minimum base quantity: {} {} ({} lots)",
        spec.format_quantity(spec.minimum_quantity()),
        product.base_currency_id,
        spec.minimum_quantity().lots(),
    );

    println!(
        "Reported minimum quote size: {} {}",
        product.quote_min_size, product.quote_currency_id,
    );

    println!("Disabled: {}", product.is_disabled);
    println!("Trading disabled: {}", product.trading_disabled);
    println!("Cancel only: {}", product.cancel_only);
    println!("Limit only: {}", product.limit_only);
    println!("Post only: {}", product.post_only);

    println!(
        "Public metadata only; account eligibility and order constraints \
         are not fully validated."
    );

    Ok(())
}
