//! Offline-only configurable BTC-USD passive buy planning.
//!
//! The report has no client order ID, portfolio, approval, order payload,
//! or live conversion. Only the positive-offset arithmetic is shared with
//! the existing read-only preview.

use pauli_coinbase::{PublicProduct, book::TopOfBook, parse_increment};
use pauli_core::Side;
use pauli_core::instrument::InstrumentSpec;
use serde::{Deserialize, Serialize};

use super::{MarketPolicy, check_post_only_limit, exact_price_ticks, passive_limit};
use crate::budget::{FEE_BUFFER_BPS, OfflineBudget};
use crate::decimal::ExactDecimal;
use crate::{IntentError, failure};

pub const DEFAULT_OFFSET_BPS: u32 = 5;
pub const MAX_OFFSET_BPS: u32 = 50;
pub const MIN_OFFSET_TICKS: u64 = 10;

/// Legacy positive-offset arithmetic, shared by planning and read-only
/// preview. Ceiling rounding keeps the price at least the requested
/// distance below the bid.
pub fn passive_offset_ticks(bid_ticks: u64, offset_bps: u32) -> Result<u64, IntentError> {
    if bid_ticks == 0 {
        return Err(failure("bid must be positive"));
    }
    if !(1..=MAX_OFFSET_BPS).contains(&offset_bps) {
        return Err(failure("offset must be between 1 and 50 basis points"));
    }
    let rounded = (u128::from(bid_ticks) * u128::from(offset_bps)).div_ceil(10_000);
    let ticks = u64::try_from(rounded)
        .map_err(|_| failure("passive offset exceeds tick range"))?
        .max(MIN_OFFSET_TICKS);
    if ticks >= bid_ticks {
        return Err(failure("passive offset would produce a nonpositive price"));
    }
    Ok(ticks)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PassiveSnapshot {
    pub product: PublicProduct,
    pub book: TopOfBook,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OfflineBuyPlan {
    pub schema: &'static str,
    pub mode: &'static str,
    pub product_id: String,
    pub side: &'static str,
    pub order_policy: &'static str,
    pub observation_time_ms: u64,
    pub venue_time_ms: u64,
    pub received_at_ms: u64,
    pub bid_usd: String,
    pub ask_usd: String,
    pub spread_ticks: u64,
    pub offset_bps: u32,
    pub offset_ticks: u64,
    pub hard_ceiling_usd: String,
    pub limit_usd: String,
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

impl PassiveSnapshot {
    /// The caller supplies a local/replay observation clock. An explicit
    /// zero offset means join the observed bid in offline planning only.
    /// Positive offsets use the existing preview's 10-tick minimum.
    /// The ceiling is tick-aligned and never silently clamps a computed
    /// price: an exceeded ceiling refuses the entire plan.
    pub fn plan_buy(
        &self,
        now_ms: u64,
        market_policy: MarketPolicy,
        budget: OfflineBudget,
        offset_bps: u32,
        ceiling_usd: &str,
    ) -> Result<OfflineBuyPlan, IntentError> {
        let p = &self.product;
        if p.product_id != "BTC-USD"
            || p.status != "online"
            || p.trading_disabled
            || p.is_disabled
            || p.cancel_only
        {
            return Err(failure(
                "expected online BTC-USD permitting new limit orders",
            ));
        }
        let spec = p.instrument_spec().map_err(|e| failure(e.to_string()))?;
        self.plan_buy_with_spec(spec, now_ms, market_policy, budget, offset_bps, ceiling_usd)
    }

    // Only the BTC compatibility entry point or a verified SpotPlanning
    // observation may reach this shared arithmetic.
    pub(super) fn plan_buy_with_spec(
        &self,
        spec: InstrumentSpec,
        now_ms: u64,
        market_policy: MarketPolicy,
        budget: OfflineBudget,
        offset_bps: u32,
        ceiling_usd: &str,
    ) -> Result<OfflineBuyPlan, IntentError> {
        let p = &self.product;
        let bid = passive_limit(&spec, &self.book, Side::Buy, 0, now_ms, market_policy)?;
        let ask = passive_limit(&spec, &self.book, Side::Sell, 0, now_ms, market_policy)?;
        check_displayed_sizes(&spec, &self.book)?;

        let offset_ticks = if offset_bps == 0 {
            0
        } else {
            passive_offset_ticks(bid.ticks(), offset_bps)?
        };
        let limit = passive_limit(
            &spec,
            &self.book,
            Side::Buy,
            offset_ticks,
            now_ms,
            market_policy,
        )?;
        let ceiling = exact_price_ticks(ceiling_usd, &spec)?;
        if limit.ticks() > ceiling {
            return Err(failure("selected passive price exceeds hard ceiling"));
        }
        check_post_only_limit(&spec, &self.book, Side::Buy, limit, now_ms, market_policy)?;

        let sizing = budget.size(&spec, limit)?;
        let minimum = ExactDecimal::parse(&p.quote_min_size)?;
        if minimum.is_zero() || sizing.limit_notional.compare(minimum)?.is_lt() {
            return Err(failure("invalid or unmet quote minimum"));
        }

        Ok(OfflineBuyPlan {
            schema: "pauli.offline-passive-buy-plan.v1",
            mode: "OfflineOnly",
            product_id: p.product_id.clone(),
            side: "BUY",
            order_policy: "post-only-gtc",
            observation_time_ms: now_ms,
            venue_time_ms: self.book.venue_time_ms,
            received_at_ms: self.book.received_at_ms,
            bid_usd: spec.format_price(bid),
            ask_usd: spec.format_price(ask),
            spread_ticks: ask.ticks() - bid.ticks(),
            offset_bps,
            offset_ticks,
            hard_ceiling_usd: spec.price_increment().format_count(ceiling),
            limit_usd: spec.format_price(limit),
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

fn check_displayed_sizes(spec: &InstrumentSpec, book: &TopOfBook) -> Result<(), IntentError> {
    let lot = spec.quantity_increment();
    for value in [&book.bid_size, &book.ask_size] {
        let size = parse_increment(value).map_err(|_| failure("invalid displayed size"))?;
        let numerator = u128::from(size.atoms()) * 10_u128.pow(lot.scale());
        let denominator = u128::from(lot.atoms()) * 10_u128.pow(size.scale());
        if numerator % denominator != 0 || numerator / denominator > u128::from(u64::MAX) {
            return Err(failure("displayed size must fit whole lots"));
        }
    }
    Ok(())
}
