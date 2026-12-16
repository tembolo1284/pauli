//! Collection of product rules, portfolio permissions and balances.
//!
//! Product rules are public data. Permission and account observations
//! use authenticated reads.
//!
//! The observations are sequential, not an atomic snapshot.
//! Permission observations are checked before and after collection.

use std::collections::BTreeSet;
use std::io::Read;
use std::time::{SystemTime, UNIX_EPOCH};

use pauli_core::instrument::InstrumentSpec;
use serde::Deserialize;

use crate::authenticated::{KeyPermissions, ReadOnlyClient};
use crate::{
    CoinbaseError, MAX_RESPONSE_BYTES, PUBLIC_PRODUCTS_URL, PublicClient, PublicProduct,
    validate_product_id,
};

const PERMISSIONS_PATH: &str = "/api/v3/brokerage/key_permissions";
const ACCOUNTS_PATH: &str = "/api/v3/brokerage/accounts";

#[derive(Debug, Clone, Deserialize)]
pub struct ObservedProduct {
    #[serde(flatten)]
    pub product: PublicProduct,

    pub base_max_size: String,
    pub quote_max_size: String,
    pub view_only: bool,
    pub auction_mode: bool,
}

impl ObservedProduct {
    pub fn instrument_spec(&self) -> Result<InstrumentSpec, CoinbaseError> {
        self.product.instrument_spec()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PortfolioPermissions {
    pub can_view: bool,
    pub can_trade: bool,
    pub can_transfer: bool,
    pub portfolio_uuid: String,
}

impl PortfolioPermissions {
    pub fn validate_read_only(&self) -> Result<(), CoinbaseError> {
        KeyPermissions {
            can_view: self.can_view,
            can_trade: self.can_trade,
            can_transfer: self.can_transfer,
        }
        .validate_read_only()?;

        if self.portfolio_uuid.is_empty() {
            return Err(failure("permission response lacks portfolio identity"));
        }

        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ObservedBalance {
    pub value: String,
    pub currency: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ScopedAccount {
    pub uuid: String,
    pub retail_portfolio_id: String,
    pub currency: String,
    pub active: bool,
    pub ready: bool,
    pub available_balance: ObservedBalance,
    pub hold: ObservedBalance,
}

#[derive(Deserialize)]
struct AccountsPage {
    accounts: Vec<ScopedAccount>,
    has_next: bool,
    cursor: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CollectedSnapshot {
    pub product_observed_at: u64,
    pub permissions_observed_at: u64,
    pub balances_observed_at: u64,

    pub product: ObservedProduct,
    pub permissions: PortfolioPermissions,
    pub accounts: Vec<ScopedAccount>,
}

impl CollectedSnapshot {
    pub fn validate_scope(&self) -> Result<(), CoinbaseError> {
        self.permissions.validate_read_only()?;

        let mut seen = BTreeSet::new();

        for account in &self.accounts {
            if account.uuid.is_empty() || !seen.insert(&account.uuid) {
                return Err(failure("missing or repeated account identity"));
            }

            if account.retail_portfolio_id != self.permissions.portfolio_uuid {
                return Err(failure(
                    "account portfolio does not match API key portfolio",
                ));
            }

            if account.currency != account.available_balance.currency
                || account.currency != account.hold.currency
            {
                return Err(failure("account balance currency mismatch"));
            }
        }

        Ok(())
    }
}

impl PublicClient {
    pub fn get_product_rules(&self, product_id: &str) -> Result<ObservedProduct, CoinbaseError> {
        validate_product_id(product_id)?;

        let response = self
            .http
            .get(format!("{PUBLIC_PRODUCTS_URL}/{product_id}"))
            .header("Accept", "application/json")
            .header("Cache-Control", "no-cache")
            .send()
            .map_err(|_| failure("product rules request failed"))?;

        if !response.status().is_success() {
            return Err(failure(format!(
                "product rules returned HTTP {}",
                response.status().as_u16()
            )));
        }

        let mut body = Vec::new();

        response
            .take((MAX_RESPONSE_BYTES + 1) as u64)
            .read_to_end(&mut body)
            .map_err(|_| failure("cannot read product rules"))?;

        if body.len() > MAX_RESPONSE_BYTES {
            return Err(failure("product rules exceed response limit"));
        }

        let product: ObservedProduct = serde_json::from_slice(&body)
            .map_err(|_| failure("invalid product rules response schema"))?;

        if product.product.product_id != product_id {
            return Err(failure("product rules response identity mismatch"));
        }

        product.instrument_spec()?;

        Ok(product)
    }
}

impl ReadOnlyClient {
    pub fn collect_snapshot(
        &self,
        public: &PublicClient,
        product_id: &str,
    ) -> Result<CollectedSnapshot, CoinbaseError> {
        validate_product_id(product_id)?;

        let permissions_observed_at = now_seconds()?;

        let permissions: PortfolioPermissions = self.get(PERMISSIONS_PATH, &[])?;

        permissions.validate_read_only()?;

        let product_observed_at = now_seconds()?;
        let product = public.get_product_rules(product_id)?;

        let balances_observed_at = now_seconds()?;
        let mut accounts = Vec::new();
        let mut cursor: Option<String> = None;
        let mut seen_cursors = BTreeSet::new();
        let mut finished = false;

        for _ in 0..100 {
            let mut query = vec![("limit", "250".to_owned())];

            if let Some(value) = &cursor {
                query.push(("cursor", value.clone()));
            }

            let page: AccountsPage = self.get(ACCOUNTS_PATH, &query)?;

            if accounts.len() + page.accounts.len() > 25_000 {
                return Err(failure("snapshot account limit exceeded"));
            }

            accounts.extend(page.accounts);

            if !page.has_next {
                finished = true;
                break;
            }

            let next = page
                .cursor
                .filter(|value| !value.is_empty() && value.len() <= 4096)
                .ok_or_else(|| failure("invalid snapshot account cursor"))?;

            if !seen_cursors.insert(next.clone()) {
                return Err(failure("snapshot account cursor cycle"));
            }

            cursor = Some(next);
        }

        if !finished {
            return Err(failure("snapshot account page limit exceeded"));
        }

        let permissions_after: PortfolioPermissions = self.get(PERMISSIONS_PATH, &[])?;

        if permissions_after != permissions {
            return Err(failure(
                "API key permissions or portfolio changed during collection",
            ));
        }

        let snapshot = CollectedSnapshot {
            product_observed_at,
            permissions_observed_at,
            balances_observed_at,
            product,
            permissions,
            accounts,
        };

        snapshot.validate_scope()?;

        Ok(snapshot)
    }
}

fn now_seconds() -> Result<u64, CoinbaseError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .map_err(|_| failure("system clock is before Unix epoch"))
}

fn failure(message: impl Into<String>) -> CoinbaseError {
    CoinbaseError::new(message)
}
