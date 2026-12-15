//! Public Coinbase Advanced Trade product discovery.
//!
//! This module performs unauthenticated reads only.
//! It does not load credentials or submit orders.

pub mod authenticated;
pub mod history;
pub mod reconciliation;

use std::error::Error;
use std::fmt;
use std::io::Read;
use std::num::NonZeroU64;
use std::time::Duration;

use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::{InstrumentId, Quantity};
use reqwest::blocking::Client;
use serde::Deserialize;

const PUBLIC_PRODUCTS_URL: &str = "https://api.coinbase.com/api/v3/brokerage/market/products";

const MAX_RESPONSE_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoinbaseError(String);

impl CoinbaseError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for CoinbaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for CoinbaseError {}

fn invalid(error: impl fmt::Display) -> CoinbaseError {
    CoinbaseError::new(error.to_string())
}

/// Selected fields from Coinbase's public product response.
///
/// Decimal strings are preserved exactly. Unknown response fields
/// are ignored by serde.
///
/// These fields are not a complete set of trading constraints.
#[derive(Debug, Clone, Deserialize)]
pub struct PublicProduct {
    pub product_id: String,
    pub product_type: String,
    pub base_currency_id: String,
    pub quote_currency_id: String,
    pub base_increment: String,
    pub price_increment: String,
    pub base_min_size: String,
    pub quote_min_size: String,
    pub status: String,
    pub trading_disabled: bool,
    pub is_disabled: bool,
    pub cancel_only: bool,
    pub limit_only: bool,
    pub post_only: bool,
}

impl PublicProduct {
    /// Builds spot instrument metadata using exact integer arithmetic.
    ///
    /// Minimum base size is rounded upward to a whole internal lot.
    /// Price tick size comes from price_increment, not quote_increment.
    ///
    /// This does not establish account eligibility or permission to
    /// trade. Minimum notional and other constraints remain separate.
    pub fn instrument_spec(&self) -> Result<InstrumentSpec, CoinbaseError> {
        validate_product_id(&self.product_id)?;

        if self.product_type != "SPOT" {
            return Err(CoinbaseError::new("only SPOT products are supported"));
        }

        if !valid_currency(&self.base_currency_id) || !valid_currency(&self.quote_currency_id) {
            return Err(CoinbaseError::new("invalid currency identifier"));
        }

        let expected_product = format!("{}-{}", self.base_currency_id, self.quote_currency_id,);

        if self.product_id != expected_product {
            return Err(CoinbaseError::new(
                "product identifier does not match currency identifiers",
            ));
        }

        let quantity_increment = parse_increment(&self.base_increment)?;
        let price_increment = parse_increment(&self.price_increment)?;
        let minimum = parse_increment(&self.base_min_size)?;

        let scale = minimum.scale().max(quantity_increment.scale());

        let minimum_atoms = u128::from(minimum.atoms()) * 10_u128.pow(scale - minimum.scale());

        let lot_atoms = u128::from(quantity_increment.atoms())
            * 10_u128.pow(scale - quantity_increment.scale());

        let lots = minimum_atoms / lot_atoms + u128::from(minimum_atoms % lot_atoms != 0);

        let lots = u64::try_from(lots)
            .map_err(|_| CoinbaseError::new("minimum quantity exceeds internal range"))?;

        let id = InstrumentId::new(format!(
            "CRYPTO:SPOT:{}:{}",
            self.base_currency_id, self.quote_currency_id,
        ))
        .map_err(invalid)?;

        InstrumentSpec::new(
            id,
            self.product_id.clone(),
            quantity_increment,
            price_increment,
            Quantity::new(lots).map_err(invalid)?,
        )
        .map_err(invalid)
    }
}

/// A blocking client intended for startup checks and CLI tools.
///
/// A future streaming service should own its network I/O separately
/// from the order-state processing loop.
pub struct PublicClient {
    http: Client,
}

impl PublicClient {
    pub fn new() -> Result<Self, CoinbaseError> {
        let http = Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("pauli-coinbase/0.1.0")
            .build()
            .map_err(invalid)?;

        Ok(Self { http })
    }

    pub fn get_product(&self, product_id: &str) -> Result<PublicProduct, CoinbaseError> {
        validate_product_id(product_id)?;

        let response = self
            .http
            .get(format!("{PUBLIC_PRODUCTS_URL}/{product_id}"))
            .header("Accept", "application/json")
            .send()
            .map_err(invalid)?
            .error_for_status()
            .map_err(invalid)?;

        // Enforce a limit while reading, even if Content-Length is absent.
        let mut body = Vec::new();

        response
            .take((MAX_RESPONSE_BYTES + 1) as u64)
            .read_to_end(&mut body)
            .map_err(invalid)?;

        if body.len() > MAX_RESPONSE_BYTES {
            return Err(CoinbaseError::new(
                "public product response exceeds size limit",
            ));
        }

        let product: PublicProduct = serde_json::from_slice(&body).map_err(invalid)?;

        if product.product_id != product_id {
            return Err(CoinbaseError::new(
                "response product does not match requested product",
            ));
        }

        Ok(product)
    }
}

/// Parses a positive fixed decimal with at most 18 fractional digits.
///
/// Scientific notation, signs, whitespace and zero are rejected.
/// The unscaled coefficient must fit in u64.
pub fn parse_increment(value: &str) -> Result<DecimalIncrement, CoinbaseError> {
    if value.is_empty() || value.len() > 40 {
        return Err(CoinbaseError::new("invalid decimal length"));
    }

    let (whole, fraction) = match value.split_once('.') {
        Some((whole, fraction)) => {
            if fraction.is_empty() {
                return Err(CoinbaseError::new("empty decimal fraction"));
            }
            (whole, fraction)
        }
        None => (value, ""),
    };

    if whole.is_empty()
        || fraction.len() > 18
        || !whole.bytes().all(|byte| byte.is_ascii_digit())
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(CoinbaseError::new(
            "expected a positive fixed decimal with at most 18 places",
        ));
    }

    let mut atoms = 0_u64;

    for byte in whole.bytes().chain(fraction.bytes()) {
        atoms = atoms
            .checked_mul(10)
            .and_then(|value| value.checked_add(u64::from(byte - b'0')))
            .ok_or_else(|| CoinbaseError::new("decimal coefficient exceeds u64"))?;
    }

    let atoms =
        NonZeroU64::new(atoms).ok_or_else(|| CoinbaseError::new("decimal must be positive"))?;

    DecimalIncrement::new(atoms, fraction.len() as u32).map_err(invalid)
}

fn valid_currency(value: &str) -> bool {
    !value.is_empty() && value.len() <= 32 && value.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn validate_product_id(value: &str) -> Result<(), CoinbaseError> {
    let (base, quote) = value
        .split_once('-')
        .ok_or_else(|| CoinbaseError::new("expected BASE-QUOTE product"))?;

    if !valid_currency(base) || !valid_currency(quote) {
        return Err(CoinbaseError::new("invalid product identifier"));
    }

    Ok(())
}
