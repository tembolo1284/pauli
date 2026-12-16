use pauli_coinbase::snapshots::{
    CollectedSnapshot, ObservedProduct, PortfolioPermissions, ScopedAccount,
};

const PORTFOLIO: &str = "11111111-1111-1111-1111-111111111111";

fn product() -> ObservedProduct {
    serde_json::from_value(serde_json::json!({
        "product_id": "BTC-USD",
        "product_type": "SPOT",
        "base_currency_id": "BTC",
        "quote_currency_id": "USD",
        "base_increment": "0.00000001",
        "price_increment": "0.01",
        "base_min_size": "0.00000001",
        "base_max_size": "10",
        "quote_min_size": "1",
        "quote_max_size": "1000000",
        "status": "online",
        "trading_disabled": false,
        "is_disabled": false,
        "cancel_only": false,
        "limit_only": false,
        "post_only": false,
        "view_only": false,
        "auction_mode": false
    }))
    .unwrap()
}

fn account() -> ScopedAccount {
    serde_json::from_value(serde_json::json!({
        "uuid": "account-1",
        "retail_portfolio_id": PORTFOLIO,
        "currency": "USD",
        "active": true,
        "ready": true,
        "available_balance": {
            "value": "10",
            "currency": "USD"
        },
        "hold": {
            "value": "0",
            "currency": "USD"
        }
    }))
    .unwrap()
}

fn snapshot() -> CollectedSnapshot {
    CollectedSnapshot {
        product_observed_at: 1000,
        permissions_observed_at: 1000,
        balances_observed_at: 1000,
        product: product(),
        permissions: PortfolioPermissions {
            can_view: true,
            can_trade: false,
            can_transfer: false,
            portfolio_uuid: PORTFOLIO.to_owned(),
        },
        accounts: vec![account()],
    }
}

#[test]
fn matching_portfolio_scope_is_accepted() {
    assert!(snapshot().validate_scope().is_ok());
}

#[test]
fn mismatched_portfolio_scope_is_rejected() {
    let mut snapshot = snapshot();
    snapshot.accounts[0].retail_portfolio_id = "different".to_owned();

    assert!(snapshot.validate_scope().is_err());
}

#[test]
fn duplicate_account_identity_is_rejected() {
    let mut snapshot = snapshot();
    snapshot.accounts.push(snapshot.accounts[0].clone());

    assert!(snapshot.validate_scope().is_err());
}

#[test]
fn missing_permission_portfolio_is_rejected() {
    let mut snapshot = snapshot();
    snapshot.permissions.portfolio_uuid.clear();

    assert!(snapshot.validate_scope().is_err());
}

#[test]
fn elevated_key_is_rejected_by_read_only_collector_policy() {
    let mut snapshot = snapshot();
    snapshot.permissions.can_trade = true;

    assert!(snapshot.validate_scope().is_err());
}

#[test]
fn selected_product_rules_preserve_exact_increments() {
    let spec = product().instrument_spec().unwrap();

    assert_eq!(spec.quantity_increment().format_count(1), "0.00000001");
    assert_eq!(spec.price_increment().format_count(1), "0.01");
}
