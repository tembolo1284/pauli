//! Product-specific spot units for offline onboarding.
//!
//! A validated public observation is not a venue permission, risk approval,
//! executable intent or authorization. Existing BTC order paths are unchanged.

use pauli_coinbase::{PublicProduct, book::TopOfBook, parse_increment};
use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};

use crate::decimal::ExactDecimal;
use crate::market::{MarketPolicy, passive_limit};
use crate::{IntentError, failure};
use pauli_core::Side;

/// Canonical USD spot universe. Recognition is not execution eligibility.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpotProduct {
    Btc,
    Eth,
    Sol,
    Ada,
    Xrp,
    Link,
}

impl SpotProduct {
    pub const ALL: [Self; 6] = [
        Self::Btc,
        Self::Eth,
        Self::Sol,
        Self::Ada,
        Self::Xrp,
        Self::Link,
    ];

    pub fn parse(product_id: &str) -> Result<Self, IntentError> {
        Self::ALL
            .into_iter()
            .find(|p| p.product_id() == product_id)
            .ok_or_else(|| failure("unrecognized canonical USD spot product"))
    }

    pub const fn base_currency(self) -> &'static str {
        match self {
            Self::Btc => "BTC",
            Self::Eth => "ETH",
            Self::Sol => "SOL",
            Self::Ada => "ADA",
            Self::Xrp => "XRP",
            Self::Link => "LINK",
        }
    }

    pub const fn product_id(self) -> &'static str {
        match self {
            Self::Btc => "BTC-USD",
            Self::Eth => "ETH-USD",
            Self::Sol => "SOL-USD",
            Self::Ada => "ADA-USD",
            Self::Xrp => "XRP-USD",
            Self::Link => "LINK-USD",
        }
    }

    /// Only these products have the new offline observation contract.
    /// This is deliberately not an order-policy or live allowlist.
    pub const fn offline_contract_enabled(self) -> bool {
        matches!(self, Self::Btc | Self::Eth)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpotContract {
    product: SpotProduct,
    spec: InstrumentSpec,
    minimum_base: ExactDecimal,
    minimum_quote: ExactDecimal,
    limit_only: bool,
    post_only: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BookUnits {
    pub bid_ticks: u64,
    pub ask_ticks: u64,
    pub bid_lots: u64,
    pub ask_lots: u64,
}

impl SpotContract {
    /// Bind the independently selected product, currency identities and
    /// exact observed increments. No product-specific numerical defaults.
    pub fn from_public(
        expected: SpotProduct,
        product: &PublicProduct,
    ) -> Result<Self, IntentError> {
        if !expected.offline_contract_enabled() {
            return Err(failure("product not onboarded for offline spot contracts"));
        }
        if product.product_id != expected.product_id()
            || product.product_type != "SPOT"
            || product.base_currency_id != expected.base_currency()
            || product.quote_currency_id != "USD"
        {
            return Err(failure("spot product identity mismatch"));
        }
        if product.status != "online"
            || product.is_disabled
            || product.trading_disabled
            || product.cancel_only
        {
            return Err(failure("spot product not enabled for new orders"));
        }
        let spec = product
            .instrument_spec()
            .map_err(|e| failure(e.to_string()))?;
        let minimum_quote = ExactDecimal::parse(&product.quote_min_size)?;
        if minimum_quote.is_zero() {
            return Err(failure("quote minimum must be positive"));
        }
        Ok(Self {
            product: expected,
            spec,
            minimum_base: ExactDecimal::parse(&product.base_min_size)?,
            minimum_quote,
            limit_only: product.limit_only,
            post_only: product.post_only,
        })
    }

    pub fn product(&self) -> SpotProduct {
        self.product
    }

    pub fn instrument(&self) -> &InstrumentSpec {
        &self.spec
    }

    pub fn minimum_quote(&self) -> ExactDecimal {
        self.minimum_quote
    }

    /// Conservative compatibility with the existing offline IOC rules.
    /// Public flags alone never establish authenticated availability.
    pub fn ioc_compatible(&self) -> bool {
        !self.limit_only && !self.post_only
    }

    /// Reject metadata drift rather than reinterpreting retained counts.
    pub fn verify_unchanged(&self, latest: &PublicProduct) -> Result<(), IntentError> {
        if &Self::from_public(self.product, latest)? != self {
            return Err(failure("spot product contract changed"));
        }
        Ok(())
    }

    /// Validate timestamps, product scope, spread and exact displayed units
    /// using the existing market checks. Displayed depth is not executable.
    pub fn book_units(
        &self,
        book: &TopOfBook,
        now_ms: u64,
        policy: MarketPolicy,
    ) -> Result<BookUnits, IntentError> {
        let bid = passive_limit(&self.spec, book, Side::Buy, 0, now_ms, policy)?;
        let ask = passive_limit(&self.spec, book, Side::Sell, 0, now_ms, policy)?;
        Ok(BookUnits {
            bid_ticks: bid.ticks(),
            ask_ticks: ask.ticks(),
            bid_lots: exact_lots(&book.bid_size, self.spec.quantity_increment())?,
            ask_lots: exact_lots(&book.ask_size, self.spec.quantity_increment())?,
        })
    }
}

fn exact_lots(value: &str, step: DecimalIncrement) -> Result<u64, IntentError> {
    let parsed = parse_increment(value).map_err(|_| failure("invalid displayed size"))?;
    // u64 coefficients times at most 10^18 fit within u128.
    let numerator = u128::from(parsed.atoms()) * 10_u128.pow(step.scale());
    let denominator = u128::from(step.atoms()) * 10_u128.pow(parsed.scale());
    if numerator % denominator != 0 {
        return Err(failure("displayed size is not aligned to instrument lots"));
    }
    u64::try_from(numerator / denominator).map_err(|_| failure("displayed size exceeds lot range"))
}
