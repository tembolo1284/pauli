type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
#[path = "../examples/pilot_wallet_support/accounts.rs"]
mod accounts;
#[allow(dead_code)]
#[path = "../examples/pilot_wallet_support/amount.rs"]
mod amount;

use accounts::select;
use pauli_coinbase::snapshots::ScopedAccount;

fn row() -> ScopedAccount {
    serde_json::from_value(serde_json::json!({
        "uuid":"test-id", "retail_portfolio_id":"test", "currency":"BTC",
        "active":true, "ready":true,
        "available_balance":{"value":"0.1","currency":"BTC"},
        "hold":{"value":"0.02","currency":"BTC"}
    }))
    .unwrap()
}

#[test]
fn single_scoped_account() {
    let b = select(&[row()], "test", "BTC").unwrap();
    assert_eq!(amount::show(b.total().unwrap()), "0.12");
    assert!(select(&[row()], "other", "BTC").is_err());
    assert!(select(&[row()], "test", "USD").is_err());
    assert!(select(&[row(), row()], "test", "BTC").is_err());
}

#[test]
fn reject_unusable_accounts() {
    let mut a = row();
    a.ready = false;
    assert!(select(&[a], "test", "BTC").is_err());
    let mut b = row();
    b.hold.currency = "USD".into();
    assert!(select(&[b], "test", "BTC").is_err());
}
