//! Read-only verification of the trading key.
//!
//! This example never calls order creation.

use std::error::Error;

use pauli_submit::live::check_trading_key;

fn main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();

    if arguments.len() != 1 {
        return Err("provide the credential file path".into());
    }

    let info = check_trading_key(&arguments[0])?;

    println!("Trading key verified");
    println!(
        "Permissions: view={} trade={} transfer={}",
        info.can_view, info.can_trade, info.can_transfer,
    );
    println!("Read-only and trading portfolio scopes match");
    println!("No order creation request was made.");

    Ok(())
}
