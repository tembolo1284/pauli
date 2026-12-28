//! Offline BTC-USD limit IOC planning and synthetic ask-side replay.

use pauli_coinbase::{PublicProduct, book::TopOfBook, parse_increment};
use pauli_core::instrument::InstrumentSpec;
use pauli_core::{ClientOrderId, NewOrder, OrderKind, PriceTicks, Side, TimeInForce};
use serde::{Deserialize, Serialize};

use super::{MarketPolicy, checked_book, exact_price_ticks};
use crate::budget::{BudgetSizing, PilotBudget};
use crate::decimal::ExactDecimal;
use crate::identity::ExecutionIdentity;
use crate::intent::OrderIntent;
use crate::{IntentError, failure};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub product: PublicProduct,
    pub book: TopOfBook,
}

#[derive(Debug)]
pub struct BuyPlan {
    spec: InstrumentSpec,
    limit: PriceTicks,
    sizing: BudgetSizing,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Replay {
    pub filled_lots: u64,
    pub canceled_lots: u64,
    pub gross_usd: ExactDecimal,
}

impl Snapshot {
    pub fn plan(
        &self,
        now_ms: u64,
        policy: MarketPolicy,
        budget: PilotBudget,
        slippage_bps: u16,
        ceiling_usd: &str,
    ) -> Result<BuyPlan, IntentError> {
        let selected = select_buy(self, now_ms, policy, slippage_bps, ceiling_usd)?;
        let spec = selected.spec;
        let limit = selected.limit;
        let sizing = budget.size(&spec, limit)?;
        check_quote_minimum(&self.product, sizing)?;

        Ok(BuyPlan {
            spec,
            limit,
            sizing,
        })
    }
}

// Private shared arithmetic: the legacy planner and the offline policy
// must not disagree on price guards or instrument eligibility.
pub(super) struct Selection {
    pub spec: InstrumentSpec,
    pub bid: u64,
    pub ask: u64,
    pub ceiling: u64,
    pub collar: u128,
    pub limit: PriceTicks,
}

pub(super) fn select_buy(
    snapshot: &Snapshot,
    now_ms: u64,
    policy: MarketPolicy,
    slippage_bps: u16,
    ceiling_usd: &str,
) -> Result<Selection, IntentError> {
    let p = &snapshot.product;

    if p.product_id != "BTC-USD"
        || p.status != "online"
        || p.is_disabled
        || p.trading_disabled
        || p.cancel_only
        || p.post_only
        || p.limit_only
    {
        return Err(failure("expected unrestricted online BTC-USD"));
    }

    let spec = p.instrument_spec().map_err(|e| failure(e.to_string()))?;
    select_buy_with_spec(snapshot, spec, now_ms, policy, slippage_bps, ceiling_usd)
}

// The caller must have checked product eligibility independently.
pub(super) fn select_buy_with_spec(
    snapshot: &Snapshot,
    spec: InstrumentSpec,
    now_ms: u64,
    policy: MarketPolicy,
    slippage_bps: u16,
    ceiling_usd: &str,
) -> Result<Selection, IntentError> {
    let (bid, ask) = checked_book(&spec, &snapshot.book, now_ms, policy)?;

    let lot = spec.quantity_increment();

    for size in [&snapshot.book.bid_size, &snapshot.book.ask_size] {
        let q = parse_increment(size).map_err(|_| failure("invalid displayed size"))?;

        let units = u128::from(q.atoms()) * 10_u128.pow(lot.scale());

        let step = u128::from(lot.atoms()) * 10_u128.pow(q.scale());

        if units % step != 0 || units / step > u128::from(u64::MAX) {
            return Err(failure("displayed size must fit whole lots"));
        }
    }

    let ceiling = exact_price_ticks(ceiling_usd, &spec)?;

    if ceiling < ask {
        return Err(failure("best ask exceeds hard ceiling"));
    }

    // Floor to whole ticks. Never round above either price bound.
    let collar = u128::from(ask) * (10_000 + u128::from(slippage_bps)) / 10_000;

    let ticks = collar.min(u128::from(ceiling)) as u64;

    let limit = PriceTicks::new(ticks).map_err(|e| failure(e.to_string()))?;

    Ok(Selection {
        spec,
        bid,
        ask,
        ceiling,
        collar,
        limit,
    })
}

pub(super) fn check_quote_minimum(
    product: &PublicProduct,
    sizing: BudgetSizing,
) -> Result<(), IntentError> {
    let minimum = ExactDecimal::parse(&product.quote_min_size)?;
    if minimum.is_zero() || sizing.limit_notional.compare(minimum)?.is_lt() {
        return Err(failure("invalid or unmet quote minimum"));
    }
    Ok(())
}

impl BuyPlan {
    pub fn sizing(&self) -> BudgetSizing {
        self.sizing
    }

    pub fn limit_price(&self) -> String {
        self.spec.format_price(self.limit)
    }

    pub fn intent(
        &self,
        identity: ExecutionIdentity,
        id: ClientOrderId,
    ) -> Result<OrderIntent, IntentError> {
        let order = NewOrder::new(
            id,
            self.spec.id().clone(),
            Side::Buy,
            self.sizing.quantity,
            OrderKind::Limit { price: self.limit },
            TimeInForce::ImmediateOrCancel,
        );

        OrderIntent::new(identity, order, self.spec.clone(), false)
    }

    /// Each pair is (USD price, available lots) at simulated arrival.
    /// Treat the supplied levels as the entire available ask side.
    pub fn replay(&self, asks: &[(&str, u64)]) -> Result<Replay, IntentError> {
        let requested = self.sizing.quantity.lots();

        let mut left = requested;
        let mut previous = 0;
        let mut tick_lots = 0_u64;

        for &(price, lots) in asks {
            let ticks = exact_price_ticks(price, &self.spec)?;

            if ticks <= previous || lots == 0 {
                return Err(failure("expected ascending asks with positive lots"));
            }

            previous = ticks;

            if ticks <= self.limit.ticks() {
                let take = left.min(lots);

                tick_lots = ticks
                    .checked_mul(take)
                    .and_then(|v| tick_lots.checked_add(v))
                    .ok_or_else(|| failure("replay notional overflow"))?;

                left -= take;
            }
        }

        let tick = ExactDecimal::from_units(1, self.spec.price_increment())?;

        let weighted = ExactDecimal::from_units(tick_lots, self.spec.quantity_increment())?;

        Ok(Replay {
            filled_lots: requested - left,
            canceled_lots: left,
            gross_usd: weighted.checked_mul(tick)?,
        })
    }
}
