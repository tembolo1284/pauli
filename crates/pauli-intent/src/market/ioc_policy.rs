//! Configurable marketable-limit planning, strictly offline.
//!
//! Reports cannot be used as order intents or execution approvals.
//! Price protection bounds execution price, not realized fees or fill size.

use serde::Serialize;

use super::MarketPolicy;
use super::ioc::{Selection, Snapshot, check_quote_minimum, select_buy};
use crate::budget::{FEE_BUFFER_BPS, OfflineBudget};
use crate::{IntentError, failure};

pub const DEFAULT_SLIPPAGE_BPS: u16 = 2;
pub const MAX_SLIPPAGE_BPS: u16 = 50;

/// Planning output only. No identities, credentials, order payload or
/// conversion to an executable order. Not deserializable as authority.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OfflineIocBuyPlan {
    pub schema: &'static str,
    pub mode: &'static str,
    pub product_id: String,
    pub side: &'static str,
    pub order_policy: &'static str,
    pub observation_time_ms: u64,
    pub requested_at_ms: u64,
    pub received_at_ms: u64,
    pub venue_time_ms: u64,
    pub bid_usd: String,
    pub ask_usd: String,
    pub spread_ticks: u64,
    pub slippage_bps: u16,
    pub collar_ticks: u64,
    pub hard_ceiling_usd: String,
    pub ceiling_constrained: bool,
    pub limit_usd: String,
    pub limit_ticks: u64,
    pub advance_ticks: u64,
    pub quantity_lots: u64,
    pub base_size: String,
    pub modeled_budget_cents: u64,
    pub limit_notional_usd: String,
    pub rounded_notional_cents: u64,
    pub fee_buffer_bps: u64,
    pub modeled_fee_reserve_cents: u64,
    pub modeled_total_reserve_cents: u64,
    pub unused_budget_cents: u64,
    pub venue_preview_verified: bool,
    pub risk_approved: bool,
    pub reservation_created: bool,
    pub trading_authorized: bool,
    pub submission_requests: u64,
}

impl Snapshot {
    /// Cross the observed spread with a limit, never an unprotected market
    /// order. Zero slippage means the best ask, not the mid or bid.
    ///
    /// limit = min(floor(ask_ticks * (10000 + bps) / 10000), ceiling_ticks).
    /// A ceiling below the ask refuses the plan. A ceiling between ask and
    /// collar caps the limit explicitly; no subsequent repricing is implied.
    pub fn plan_offline(
        &self,
        now_ms: u64,
        policy: MarketPolicy,
        budget: OfflineBudget,
        slippage_bps: u16,
        ceiling_usd: &str,
    ) -> Result<OfflineIocBuyPlan, IntentError> {
        if slippage_bps > MAX_SLIPPAGE_BPS {
            return Err(failure("offline IOC slippage must be between 0 and 50 bps"));
        }
        let selected = select_buy(self, now_ms, policy, slippage_bps, ceiling_usd)?;
        self.offline_from_selection(now_ms, budget, slippage_bps, selected)
    }

    pub(super) fn offline_from_selection(
        &self,
        now_ms: u64,
        budget: OfflineBudget,
        slippage_bps: u16,
        selected: Selection,
    ) -> Result<OfflineIocBuyPlan, IntentError> {
        let collar_ticks = u64::try_from(selected.collar)
            .map_err(|_| failure("IOC collar exceeds internal tick range"))?;
        let spec = &selected.spec;
        let limit = selected.limit;
        let sizing = budget.size(spec, limit)?;
        check_quote_minimum(&self.product, sizing)?;

        Ok(OfflineIocBuyPlan {
            schema: "pauli.offline-ioc-buy-plan.v1",
            mode: "OfflineOnly",
            product_id: self.product.product_id.clone(),
            side: "BUY",
            order_policy: "marketable-limit-ioc",
            observation_time_ms: now_ms,
            requested_at_ms: self.book.requested_at_ms,
            received_at_ms: self.book.received_at_ms,
            venue_time_ms: self.book.venue_time_ms,
            bid_usd: spec.price_increment().format_count(selected.bid),
            ask_usd: spec.price_increment().format_count(selected.ask),
            spread_ticks: selected.ask - selected.bid,
            slippage_bps,
            collar_ticks,
            hard_ceiling_usd: spec.price_increment().format_count(selected.ceiling),
            ceiling_constrained: selected.ceiling < collar_ticks,
            limit_usd: spec.format_price(limit),
            limit_ticks: limit.ticks(),
            advance_ticks: limit.ticks() - selected.ask,
            quantity_lots: sizing.quantity.lots(),
            base_size: spec.format_quantity(sizing.quantity),
            modeled_budget_cents: budget.cents(),
            limit_notional_usd: sizing.limit_notional.to_string(),
            rounded_notional_cents: sizing.rounded_notional_cents,
            fee_buffer_bps: FEE_BUFFER_BPS,
            modeled_fee_reserve_cents: sizing.reserved_cents - sizing.rounded_notional_cents,
            modeled_total_reserve_cents: sizing.reserved_cents,
            unused_budget_cents: budget.cents() - sizing.reserved_cents,
            venue_preview_verified: false,
            risk_approved: false,
            reservation_created: false,
            trading_authorized: false,
            submission_requests: 0,
        })
    }
}
