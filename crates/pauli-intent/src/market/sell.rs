//! BTC-USD spot SELL planning from caller-supplied offline observations.
//! No order intent, reservation, approval, credentials or transport escapes.

use pauli_core::{PriceTicks, Side, instrument::InstrumentSpec};
use serde::{Deserialize, Serialize};

use super::{
    MarketPolicy, check_post_only_limit, checked_book, exact_price_ticks,
    ioc::Snapshot,
    ioc_policy::MAX_SLIPPAGE_BPS,
    passive::{MAX_OFFSET_BPS, MIN_OFFSET_TICKS},
};
use crate::budget::FEE_BUFFER_BPS;
use crate::decimal::ExactDecimal as D;
use crate::{IntentError, failure};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InventoryObservation {
    pub product_id: String,
    pub base_currency: String,
    pub observed_at_ms: u64,
    pub complete_and_idle: bool,
    pub settled_base: String,
    /// Already settled and unencumbered, not total venue balance.
    pub available_base: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SellPolicy {
    Passive { offset_bps: u32 },
    Ioc { slippage_bps: u16 },
}

#[derive(Debug, Clone, Copy)]
pub struct SellControls<'a> {
    pub base_size: &'a str,
    pub hard_floor_usd: &'a str,
    pub order_policy: SellPolicy,
}

/// An unsigned planning report, not executable or deserializable as authority.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OfflineSellPlan {
    pub schema: &'static str,
    pub mode: &'static str,
    pub product_id: String,
    pub side: &'static str,
    pub order_policy: &'static str,
    pub observation_time_ms: u64,
    pub requested_at_ms: u64,
    pub received_at_ms: u64,
    pub venue_time_ms: u64,
    pub inventory_observed_at_ms: u64,
    pub settled_base: String,
    pub available_base: String,
    pub available_whole_lots: u64,
    pub quantity_lots: u64,
    pub base_size: String,
    pub remaining_available_whole_lots: u64,
    pub bid_usd: String,
    pub ask_usd: String,
    pub spread_ticks: u64,
    pub distance_bps: u32,
    pub price_reference_usd: String,
    pub policy_limit_ticks: u64,
    pub hard_floor_usd: String,
    pub floor_constrained: bool,
    pub limit_ticks: u64,
    pub limit_usd: String,
    pub limit_notional_usd: String,
    pub modeled_fee_bps: u64,
    pub modeled_fee_usd: String,
    pub modeled_net_usd: String,
    pub venue_preview_verified: bool,
    pub risk_approved: bool,
    pub reservation_created: bool,
    pub trading_authorized: bool,
    pub submission_requests: u64,
}

impl Snapshot {
    /// Exact requested base quantity; inventory dust may not fund an extra lot.
    /// Passive sells select ask plus an offset, without floor-driven repricing.
    /// IOC sells use the maximum of a rounded-up downward bid collar and the
    /// hard floor. An IOC floor above the bid is not marketable and is refused.
    pub fn plan_sell(
        &self,
        inventory: &InventoryObservation,
        now_ms: u64,
        policy: MarketPolicy,
        controls: SellControls<'_>,
    ) -> Result<OfflineSellPlan, IntentError> {
        let p = &self.product;
        let ioc = matches!(controls.order_policy, SellPolicy::Ioc { .. });
        if p.product_id != "BTC-USD"
            || p.base_currency_id != "BTC"
            || p.quote_currency_id != "USD"
            || p.status != "online"
            || p.trading_disabled
            || p.is_disabled
            || p.cancel_only
            || (ioc && (p.limit_only || p.post_only))
        {
            return Err(failure("BTC-USD does not permit the selected sell policy"));
        }
        let spec = p.instrument_spec().map_err(|e| failure(e.to_string()))?;
        self.plan_sell_with_spec(spec, inventory, now_ms, policy, controls)
    }

    pub(super) fn plan_sell_with_spec(
        &self,
        spec: InstrumentSpec,
        inventory: &InventoryObservation,
        now_ms: u64,
        policy: MarketPolicy,
        controls: SellControls<'_>,
    ) -> Result<OfflineSellPlan, IntentError> {
        let p = &self.product;
        let (bid, ask) = checked_book(&spec, &self.book, now_ms, policy)?;
        let lot = spec.quantity_increment();
        for size in [&self.book.bid_size, &self.book.ask_size] {
            let d = D::parse(size)?;
            let n = d.floor_units(lot)?;
            if n == 0 || d != D::from_units(n, lot)? {
                return Err(failure("displayed size must be positive whole lots"));
            }
        }
        let (settled, available) = checked_inventory(inventory, p, now_ms, policy)?;
        let available_lots = available.floor_units(lot)?;
        let requested = D::parse(controls.base_size)?;
        let quantity = requested.floor_units(lot)?;
        if requested != D::from_units(quantity, lot)?
            || quantity < spec.minimum_quantity().lots()
            || quantity > available_lots
        {
            return Err(failure(
                "sell size must be whole lots within settled available inventory and minimum",
            ));
        }

        let floor = exact_price_ticks(controls.hard_floor_usd, &spec)?;
        let (kind, bps, reference, policy_limit, ticks) = match controls.order_policy {
            SellPolicy::Passive { offset_bps } => {
                if offset_bps > MAX_OFFSET_BPS {
                    return Err(failure("passive offset exceeds 50 bps"));
                }
                let offset = if offset_bps == 0 {
                    0
                } else {
                    u64::try_from((u128::from(ask) * u128::from(offset_bps)).div_ceil(10_000))
                        .map_err(|_| failure("sell offset overflow"))?
                        .max(MIN_OFFSET_TICKS)
                };
                let ticks = ask
                    .checked_add(offset)
                    .ok_or_else(|| failure("sell price overflow"))?;
                if ticks < floor {
                    return Err(failure("passive sell price below hard floor"));
                }
                check_post_only_limit(
                    &spec,
                    &self.book,
                    Side::Sell,
                    PriceTicks::new(ticks).map_err(|e| failure(e.to_string()))?,
                    now_ms,
                    policy,
                )?;
                ("post-only-gtc", offset_bps, ask, ticks, ticks)
            }
            SellPolicy::Ioc { slippage_bps } => {
                if slippage_bps > MAX_SLIPPAGE_BPS || floor > bid {
                    return Err(failure("IOC slippage exceeds 50 bps or floor exceeds bid"));
                }
                // Ceil: the selected limit must never be below the collar.
                let collar =
                    (u128::from(bid) * (10_000 - u128::from(slippage_bps))).div_ceil(10_000);
                let collar = u64::try_from(collar).map_err(|_| failure("sell collar overflow"))?;
                (
                    "marketable-limit-ioc",
                    u32::from(slippage_bps),
                    bid,
                    collar,
                    collar.max(floor),
                )
            }
        };
        let price = PriceTicks::new(ticks).map_err(|e| failure(e.to_string()))?;
        let gross = requested.checked_mul(D::from_units(ticks, spec.price_increment())?)?;
        let minimum = D::parse(&p.quote_min_size)?;
        if minimum.is_zero() || gross.compare(minimum)?.is_lt() {
            return Err(failure("invalid or unmet quote minimum"));
        }
        // Model a 100 bp deduction from limit notional, not an actual fee
        // quote or a guarantee that the entire quantity will execute.
        let fee = gross.checked_mul(D::parse(&format!("0.{FEE_BUFFER_BPS:04}"))?)?;
        let net = gross.checked_mul(D::parse(&format!("0.{:04}", 10_000 - FEE_BUFFER_BPS))?)?;
        let format = |n| spec.price_increment().format_count(n);
        Ok(OfflineSellPlan {
            schema: "pauli.offline-spot-sell-plan.v1",
            mode: "OfflineOnly",
            product_id: p.product_id.clone(),
            side: "SELL",
            order_policy: kind,
            observation_time_ms: now_ms,
            requested_at_ms: self.book.requested_at_ms,
            received_at_ms: self.book.received_at_ms,
            venue_time_ms: self.book.venue_time_ms,
            inventory_observed_at_ms: inventory.observed_at_ms,
            settled_base: settled.to_string(),
            available_base: available.to_string(),
            available_whole_lots: available_lots,
            quantity_lots: quantity,
            base_size: lot.format_count(quantity),
            remaining_available_whole_lots: available_lots - quantity,
            bid_usd: format(bid),
            ask_usd: format(ask),
            spread_ticks: ask - bid,
            distance_bps: bps,
            price_reference_usd: format(reference),
            policy_limit_ticks: policy_limit,
            hard_floor_usd: format(floor),
            floor_constrained: ticks != policy_limit,
            limit_ticks: ticks,
            limit_usd: spec.format_price(price),
            limit_notional_usd: gross.to_string(),
            modeled_fee_bps: FEE_BUFFER_BPS,
            modeled_fee_usd: fee.to_string(),
            modeled_net_usd: net.to_string(),
            venue_preview_verified: false,
            risk_approved: false,
            reservation_created: false,
            trading_authorized: false,
            submission_requests: 0,
        })
    }
}

pub(super) fn checked_inventory(
    inventory: &InventoryObservation,
    p: &pauli_coinbase::PublicProduct,
    now_ms: u64,
    policy: MarketPolicy,
) -> Result<(D, D), IntentError> {
    if inventory.product_id != p.product_id
        || inventory.base_currency != p.base_currency_id
        || !inventory.complete_and_idle
        || now_ms
            .checked_sub(inventory.observed_at_ms)
            .is_none_or(|age| age > policy.max_quote_age_ms)
    {
        return Err(failure(
            "inventory observation invalid, stale or out of scope",
        ));
    }
    let settled = D::parse(&inventory.settled_base)?;
    let available = D::parse(&inventory.available_base)?;
    if available.compare(settled)?.is_gt() {
        return Err(failure("available inventory exceeds settled inventory"));
    }
    Ok((settled, available))
}
