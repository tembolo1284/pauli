//! ETH spot diagnostic. A preview is neither a fill nor an approval.
use pauli_coinbase::authenticated::eth::{EthPreviewRequest, EthPreviewResponse};
use pauli_core::{PriceTicks, Quantity};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::budget::OfflineBudget;
use crate::context::PreflightContext;
use crate::decimal::ExactDecimal as D;
use crate::identity::ExecutionIdentity;
use crate::ioc_preview::{MAX_WINDOW_MS, POLICY, Source};
use crate::market::{
    ioc::Snapshot,
    sell::{InventoryObservation, SellControls, SellPolicy},
    spot_policy::SpotPlanning,
};
use crate::spot_contract::{BookUnits, SpotContract, SpotProduct};
use crate::{IntentError, failure};

pub use pauli_coinbase::authenticated::eth::EthPreviewKind as Kind;
mod evidence;
pub use evidence::{VerifiedDiagnostic, load_verified, save, verify};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Controls {
    pub portfolio_id: String,
    pub kind: Kind,
    /// USD budget for buys; exact base quantity for sells.
    pub amount: String,
    pub distance_bps: u16,
    /// Hard ceiling for buys; hard floor for sells.
    pub price_bound_usd: String,
}

impl Controls {
    pub fn validate(&self) -> Result<(), IntentError> {
        ExecutionIdentity::new("eth-preview", "spot", &self.portfolio_id)?;
        if self.distance_bps > 50 || D::parse(&self.price_bound_usd)?.is_zero() {
            return Err(failure("invalid ETH diagnostic distance or price bound"));
        }
        if self.kind.is_buy() {
            OfflineBudget::from_usd(&self.amount)?;
        } else if D::parse(&self.amount)?.is_zero() {
            return Err(failure("ETH sell size is zero"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub account_id: String,
    pub context: PreflightContext,
    pub market: Snapshot,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    pub source: Source,
    pub controls: Controls,
    pub initial: Observation,
    pub selected_at_ms: u64,
    pub preview_started_at_ms: u64,
    pub preview_finished_at_ms: u64,
    pub response: EthPreviewResponse,
    pub final_collection_started_at_ms: u64,
    pub final_observation: Observation,
    pub finished_at_ms: u64,
}

/// Common typed economics. No executable intent or approval can be derived
/// through this API. Buy reserves are modeled, not an actual cash hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Plan {
    pub kind: Kind,
    pub quantity_lots: u64,
    pub limit_ticks: u64,
    pub base_size: String,
    pub limit_usd: String,
    pub limit_notional_usd: String,
    pub modeled_total_reserve_cents: Option<u64>,
}

pub struct Candidate {
    plan: Plan,
    request: EthPreviewRequest,
    book: BookUnits,
}

impl Candidate {
    pub fn plan(&self) -> &Plan {
        &self.plan
    }

    pub fn request(&self) -> &EthPreviewRequest {
        &self.request
    }
}

fn err(e: impl std::fmt::Display) -> IntentError {
    failure(e.to_string())
}

fn age(now: u64, then: u64, maximum: u64) -> Result<(), IntentError> {
    if now
        .checked_sub(then)
        .is_none_or(|elapsed| elapsed > maximum)
    {
        return Err(failure("ETH timestamp stale, reversed or in the future"));
    }
    Ok(())
}

fn ms(seconds: u64) -> Result<u64, IntentError> {
    seconds
        .checked_mul(1000)
        .ok_or_else(|| failure("ETH timestamp overflow"))
}

fn cents(value: u64) -> Result<D, IntentError> {
    D::parse(&format!("{}.{:02}", value / 100, value % 100))
}

fn account(c: &Controls, o: &Observation, now: u64) -> Result<D, IntentError> {
    ExecutionIdentity::new("eth-preview", "account", &o.account_id)?;
    let ctx = &o.context;
    for timestamp in [
        ctx.product_observed_at,
        ctx.permissions_observed_at,
        ctx.balances_observed_at,
    ] {
        age(now, ms(timestamp)?, POLICY.max_quote_age_ms)?;
    }
    let [balance] = ctx.balances.as_slice() else {
        return Err(failure(
            "ETH diagnostic requires exactly one funding account",
        ));
    };
    let p = &ctx.product;
    let q = &o.market.product;
    let b = &ctx.binding;
    if !b.can_view
        || b.can_trade
        || b.can_transfer
        || b.portfolio_id != c.portfolio_id
        || balance.portfolio_id != c.portfolio_id
        || balance.currency != if c.kind.is_buy() { "USD" } else { "ETH" }
        || p.product_id != "ETH-USD"
        || p.base_currency != "ETH"
        || p.quote_currency != "USD"
        || p.product_id != q.product_id
        || p.base_currency != q.base_currency_id
        || p.quote_currency != q.quote_currency_id
        || p.base_increment != q.base_increment
        || p.price_increment != q.price_increment
        || p.base_min_size != q.base_min_size
        || p.quote_min_size != q.quote_min_size
        || p.status != q.status
        || p.is_disabled != q.is_disabled
        || p.trading_disabled != q.trading_disabled
        || p.cancel_only != q.cancel_only
        || p.limit_only != q.limit_only
        || p.post_only != q.post_only
        || p.view_only
        || p.auction_mode
        || !D::parse(&balance.held)?.is_zero()
    {
        return Err(failure(
            "ETH permissions, product, account scope or outstanding hold mismatch",
        ));
    }
    for (min, max) in [
        (&p.base_min_size, &p.base_max_size),
        (&p.quote_min_size, &p.quote_max_size),
    ] {
        let min = D::parse(min)?;
        if min.is_zero() || D::parse(max)?.compare(min)?.is_lt() {
            return Err(failure("inconsistent ETH product size limits"));
        }
    }
    D::parse(&balance.available)
}

pub fn select(c: &Controls, o: &Observation, now: u64) -> Result<Candidate, IntentError> {
    c.validate()?;
    let available = account(c, o, now)?;
    let contract = SpotContract::from_public(SpotProduct::Eth, &o.market.product)?;
    let planner = SpotPlanning::new(&contract, &o.market, now, POLICY)?;
    let spec = contract.instrument();
    let (lots, limit, reserve) = match c.kind {
        Kind::PassiveBuy => {
            let p = planner.passive_buy(
                OfflineBudget::from_usd(&c.amount)?,
                c.distance_bps.into(),
                &c.price_bound_usd,
            )?;
            let d = D::parse(&p.limit_usd)?;
            let ticks = d.floor_units(spec.price_increment())?;
            if d != D::from_units(ticks, spec.price_increment())? {
                return Err(failure("ETH passive price not tick aligned"));
            }
            (p.quantity_lots, ticks, Some(p.modeled_total_reserve_cents))
        }
        Kind::IocBuy => {
            let p = planner.ioc_buy(
                OfflineBudget::from_usd(&c.amount)?,
                c.distance_bps,
                &c.price_bound_usd,
            )?;
            (
                p.quantity_lots,
                p.limit_ticks,
                Some(p.modeled_total_reserve_cents),
            )
        }
        Kind::PassiveSell | Kind::IocSell => {
            // Venue available is only a diagnostic projection, not settlement proof.
            let inventory = InventoryObservation {
                product_id: "ETH-USD".into(),
                base_currency: "ETH".into(),
                observed_at_ms: ms(o.context.balances_observed_at)?,
                complete_and_idle: true,
                settled_base: available.to_string(),
                available_base: available.to_string(),
            };
            let p = planner.sell(
                &inventory,
                SellControls {
                    base_size: &c.amount,
                    hard_floor_usd: &c.price_bound_usd,
                    order_policy: if c.kind.is_passive() {
                        SellPolicy::Passive {
                            offset_bps: c.distance_bps.into(),
                        }
                    } else {
                        SellPolicy::Ioc {
                            slippage_bps: c.distance_bps,
                        }
                    },
                },
            )?;
            (p.quantity_lots, p.limit_ticks, None)
        }
    };
    let quantity = Quantity::new(lots).map_err(err)?;
    let price = PriceTicks::new(limit).map_err(err)?;
    let size = D::from_units(lots, spec.quantity_increment())?;
    let price_usd = D::from_units(limit, spec.price_increment())?;
    let gross = size.checked_mul(price_usd)?;
    if size
        .compare(D::parse(&o.context.product.base_max_size)?)?
        .is_gt()
        || gross
            .compare(D::parse(&o.context.product.quote_max_size)?)?
            .is_gt()
        || gross.compare(contract.minimum_quote())?.is_lt()
        || match reserve {
            Some(n) => available.compare(cents(n)?)?.is_lt(),
            None => available.compare(size)?.is_lt(),
        }
    {
        return Err(failure("ETH balance or venue size limits exceeded"));
    }
    let request =
        EthPreviewRequest::new(&o.market.product, quantity, price, &c.portfolio_id, c.kind)
            .map_err(err)?;
    Ok(Candidate {
        plan: Plan {
            kind: c.kind,
            quantity_lots: lots,
            limit_ticks: limit,
            base_size: spec.format_quantity(quantity),
            limit_usd: spec.format_price(price),
            limit_notional_usd: gross.to_string(),
            modeled_total_reserve_cents: reserve,
        },
        request,
        book: contract.book_units(&o.market.book, now, POLICY)?,
    })
}

fn same(a: &Candidate, b: &Candidate) -> Result<(), IntentError> {
    if a.plan != b.plan
        || a.book != b.book
        || serde_json::to_value(a.request()).map_err(err)?
            != serde_json::to_value(b.request()).map_err(err)?
    {
        return Err(failure("ETH book or plan changed; new diagnostic required"));
    }
    Ok(())
}

pub fn validate_preview_start(
    c: &Controls,
    o: &Observation,
    candidate: &Candidate,
    now: u64,
) -> Result<(), IntentError> {
    same(candidate, &select(c, o, now)?)
}

fn amount(value: Option<&str>) -> Result<D, IntentError> {
    D::parse(value.ok_or_else(|| failure("missing ETH preview decimal"))?)
}

fn estimate(
    plan: &Plan,
    o: &Observation,
    response: &EthPreviewResponse,
) -> Result<Value, IntentError> {
    if !response.errs.is_empty()
        || !response.warning.is_empty()
        || response
            .preview_id
            .as_ref()
            .is_none_or(|id| id.trim().is_empty() || id.len() > 256)
    {
        return Err(failure("unclean ETH preview"));
    }
    let size = amount(response.base_size.as_deref())?;
    let price = amount(response.est_average_filled_price.as_deref())?;
    let fee = amount(response.commission_total.as_deref())?;
    let total = amount(response.order_total.as_deref())?;
    let limit = D::parse(&plan.limit_usd)?;
    let gross = size.checked_mul(price)?;
    if size != D::parse(&plan.base_size)?
        || price.is_zero()
        || total.is_zero()
        || fee.compare(gross.checked_mul(D::parse("0.01")?)?)?.is_gt()
        || gross
            .compare(D::parse(&o.context.product.quote_max_size)?)?
            .is_gt()
        || (plan.kind.is_passive() && price != limit)
    {
        return Err(failure(
            "ETH full-size estimate, fee or passive price mismatch",
        ));
    }
    // A supplied gross must agree. Sell gross is mandatory; buy gross can
    // be derived from the exact size and average price if omitted.
    match response.quote_size.as_deref() {
        Some(quote) if D::parse(quote)? == gross => {}
        None if plan.kind.is_buy() => {}
        _ => return Err(failure("ETH preview gross mismatch")),
    }
    if plan.kind.is_buy() {
        let reserve = plan
            .modeled_total_reserve_cents
            .ok_or_else(|| failure("ETH buy reserve absent"))?;
        let worst = D::parse(&plan.limit_notional_usd)?;
        if price.compare(limit)?.is_gt()
            || (!plan.kind.is_passive()
                && price.compare(D::parse(&o.market.book.ask_price)?)?.is_lt())
            || gross.checked_add(fee)? != total
            || total.compare(cents(reserve)?)?.is_gt()
            || worst
                .checked_add(fee)?
                .compare(worst.with_buffer(100)?)?
                .is_gt()
        {
            return Err(failure("ETH buy estimate violates cost or collar"));
        }
    } else if price.compare(limit)?.is_lt()
        || (!plan.kind.is_passive() && price.compare(D::parse(&o.market.book.bid_price)?)?.is_gt())
        || total.checked_add(fee)? != gross
    {
        return Err(failure("ETH sell estimate violates proceeds or collar"));
    }
    Ok(json!({
        "estimated_average_price_usd": price.to_string(),
        "estimated_gross_usd": gross.to_string(),
        "estimated_commission_usd": fee.to_string(),
        "estimated_total_usd": total.to_string(),
    }))
}

pub fn evaluate(c: &Capture) -> Result<Value, IntentError> {
    let initial = &c.initial;
    let last = &c.final_observation;
    let a = &initial.context;
    let b = &last.context;
    let old = &initial.market.book;
    let new = &last.market.book;
    let candidate = select(&c.controls, initial, c.selected_at_ms)?;
    age(
        c.preview_started_at_ms,
        c.selected_at_ms,
        POLICY.max_quote_age_ms,
    )?;
    validate_preview_start(&c.controls, initial, &candidate, c.preview_started_at_ms)?;
    age(
        c.preview_finished_at_ms,
        c.preview_started_at_ms,
        POLICY.max_round_trip_ms,
    )?;
    age(
        c.final_collection_started_at_ms,
        c.preview_finished_at_ms,
        MAX_WINDOW_MS,
    )?;
    age(
        c.finished_at_ms,
        c.final_collection_started_at_ms,
        MAX_WINDOW_MS,
    )?;
    age(c.finished_at_ms, c.selected_at_ms, MAX_WINDOW_MS)?;
    if new.requested_at_ms < c.final_collection_started_at_ms
        || new.venue_time_ms <= old.venue_time_ms
        || new.received_at_ms <= old.received_at_ms
        || initial.market.product != last.market.product
        || initial.account_id != last.account_id
        || a.product != b.product
        || a.binding != b.binding
        || a.balances != b.balances
        || [
            (a.product_observed_at, b.product_observed_at),
            (a.permissions_observed_at, b.permissions_observed_at),
            (a.balances_observed_at, b.balances_observed_at),
        ]
        .iter()
        .any(|(old, new)| new <= old || *new < c.final_collection_started_at_ms / 1000)
    {
        return Err(failure(
            "ETH independent final observations missing or changed",
        ));
    }
    let final_candidate = select(&c.controls, last, c.finished_at_ms)?;
    same(&candidate, &final_candidate)?;
    let estimate = estimate(&candidate.plan, initial, &c.response)?;
    Ok(json!({
        "schema": "pauli.eth-preview-diagnostic.v1",
        "capture": c,
        "initial_plan": candidate.plan(),
        "preview_request": candidate.request(),
        "final_plan": final_candidate.plan(),
        "estimate": estimate,
        "diagnostic_checks_passed": true,
        "preview_response_checks_passed": true,
        "venue_preview_verified": false,
        "settled_inventory_verified": false,
        "signature_verified": false,
        "risk_approved": false,
        "reservation_created": false,
        "trading_authorized": false,
        "submission_requests": 0,
    }))
}
