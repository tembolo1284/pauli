//! Authenticated, read-only account check.
//!
//! Run from the repository root:
//! cargo run -p pauli-coinbase --example readonly_accounts -- .env_dev

use std::error::Error;
use std::path::PathBuf;

use pauli_coinbase::authenticated::ReadOnlyClient;

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args_os().skip(1);

    let path = arguments
        .next()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".env_dev"));

    if arguments.next().is_some() {
        return Err("expected at most one credential file path".into());
    }

    let client = ReadOnlyClient::from_env_file(path)?;

    let permissions = client.key_permissions()?;
    permissions.validate_read_only()?;

    println!("Authenticated with Coinbase using Ed25519");
    println!(
        "Permissions: view={} trade={} transfer={}",
        permissions.can_view, permissions.can_trade, permissions.can_transfer,
    );

    let accounts = client.accounts()?;

    println!("Accounts visible to this key: {}", accounts.len());

    for account in accounts {
        println!(
            "{} available={} held={}",
            account.currency, account.available_balance.value, account.hold.value,
        );
    }

    println!("Read-only check complete; no orders submitted.");

    Ok(())
}
