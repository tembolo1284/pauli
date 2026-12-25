//! Caller-supplied preflight evidence.
//!
//! These records are not authenticated by deserialization.
//! A future collector must obtain them from the intended destination,
//! preserve portfolio scope and record observation timestamps.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProductRules {
    pub product_id: String,
    pub base_currency: String,
    pub quote_currency: String,

    pub base_increment: String,
    pub price_increment: String,

    pub base_min_size: String,
    pub base_max_size: String,
    pub quote_min_size: String,
    pub quote_max_size: String,

    pub status: String,
    pub is_disabled: bool,
    pub trading_disabled: bool,
    pub cancel_only: bool,
    pub limit_only: bool,
    pub post_only: bool,
    pub view_only: bool,
    pub auction_mode: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortfolioBinding {
    pub portfolio_id: String,
    pub can_view: bool,
    pub can_trade: bool,
    pub can_transfer: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BalanceEvidence {
    pub portfolio_id: String,
    pub currency: String,
    pub available: String,
    pub held: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreflightContext {
    pub product_observed_at: u64,
    pub permissions_observed_at: u64,
    pub balances_observed_at: u64,

    pub product: ProductRules,
    pub binding: PortfolioBinding,
    pub balances: Vec<BalanceEvidence>,
}

#[derive(Debug, Clone, Copy)]
pub struct PreflightPolicy {
    pub max_snapshot_age_seconds: u64,
    pub fee_buffer_basis_points: u32,
}
