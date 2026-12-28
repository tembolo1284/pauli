//! BTC-USD sell preview diagnostics. No risk authorization or execution.
//! A View-only account observation is not authoritative settlement evidence.

use pauli_coinbase::authenticated::sell::{
    SellPreviewKind, SellPreviewRequest, SellPreviewResponse,
};
use pauli_core::{PriceTicks, Quantity};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::context::PreflightContext;
use crate::decimal::ExactDecimal as D;
use crate::identity::ExecutionIdentity;
use crate::ioc_preview::{MAX_WINDOW_MS, POLICY, Source};
use crate::market::ioc::Snapshot;
use crate::market::sell::{InventoryObservation, OfflineSellPlan, SellControls, SellPolicy};
use crate::{IntentError, failure};

mod evidence;
pub use evidence::{VerifiedDiagnostic, load_verified, save, verify};

const SCHEMA: &str = "pauli.spot-sell-preview-diagnostic.v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Passive,
    Ioc,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Controls {
    pub portfolio_id: String,
    pub kind: Kind,
    pub base_size: String,
    pub distance_bps: u16,
    pub hard_floor_usd: String,
}

impl Controls {
    pub fn validate(&self) -> Result<(), IntentError> {
        ExecutionIdentity::new("sell-preview", "spot", &self.portfolio_id)?;
        if self.distance_bps > 50 {
            return Err(failure("sell distance exceeds 50 bps"));
        }
        for (value, grid) in [
            (&self.base_size, "0.00000001"),
            (&self.hard_floor_usd, "0.01"),
        ] {
            let increment = pauli_coinbase::parse_increment(grid).map_err(err)?;
            let d = D::parse(value)?;
            let n = d.floor_units(increment)?;
            if n == 0 || d != D::from_units(n, increment)? {
                return Err(failure(
                    "sell size or floor is not positive whole increments",
                ));
            }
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
    pub response: SellPreviewResponse,
    pub final_collection_started_at_ms: u64,
    pub final_observation: Observation,
    pub finished_at_ms: u64,
}

pub struct Candidate {
    plan: OfflineSellPlan,
    request: SellPreviewRequest,
}

impl Candidate {
    pub fn plan(&self) -> &OfflineSellPlan {
        &self.plan
    }

    pub fn request(&self) -> &SellPreviewRequest {
        &self.request
    }
}

fn err(e: impl std::fmt::Display) -> IntentError {
    failure(e.to_string())
}

fn age(now: u64, then: u64, max: u64) -> Result<(), IntentError> {
    if now.checked_sub(then).is_none_or(|elapsed| elapsed > max) {
        return Err(failure("timestamp stale, reversed or in the future"));
    }
    Ok(())
}

fn observed_ms(seconds: u64) -> Result<u64, IntentError> {
    seconds
        .checked_mul(1000)
        .ok_or_else(|| failure("observation timestamp overflow"))
}

fn account(
    controls: &Controls,
    o: &Observation,
    now: u64,
) -> Result<InventoryObservation, IntentError> {
    let c = &o.context;
    for timestamp in [
        c.product_observed_at,
        c.permissions_observed_at,
        c.balances_observed_at,
    ] {
        age(now, observed_ms(timestamp)?, POLICY.max_quote_age_ms)?;
    }
    let [base] = c.balances.as_slice() else {
        return Err(failure("expected exactly one scoped BTC account"));
    };
    ExecutionIdentity::new("sell-preview", "account", &o.account_id)?;
    let p = &c.product;
    let q = &o.market.product;
    let binding = &c.binding;
    if !binding.can_view
        || binding.can_trade
        || binding.can_transfer
        || binding.portfolio_id != controls.portfolio_id
        || base.portfolio_id != controls.portfolio_id
        || base.currency != "BTC"
        || p.product_id != "BTC-USD"
        || p.base_currency != "BTC"
        || p.quote_currency != "USD"
        || q.product_type != "SPOT"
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
    {
        return Err(failure(
            "sell account permissions, scope or product rules mismatch",
        ));
    }
    if !D::parse(&base.held)?.is_zero() {
        return Err(failure("BTC wallet has an outstanding venue hold"));
    }
    let available = D::parse(&base.available)?.to_string();
    // This projection uses only the venue-reported available quantity.
    // Idle refers to the observed unheld account, not a global order scan.
    Ok(InventoryObservation {
        product_id: p.product_id.clone(),
        base_currency: base.currency.clone(),
        observed_at_ms: observed_ms(c.balances_observed_at)?,
        complete_and_idle: true,
        settled_base: available.clone(),
        available_base: available,
    })
}

pub fn select(controls: &Controls, o: &Observation, now: u64) -> Result<Candidate, IntentError> {
    controls.validate()?;
    let inventory = account(controls, o, now)?;
    let (order_policy, kind) = match controls.kind {
        Kind::Passive => (
            SellPolicy::Passive {
                offset_bps: controls.distance_bps.into(),
            },
            SellPreviewKind::Passive,
        ),
        Kind::Ioc => (
            SellPolicy::Ioc {
                slippage_bps: controls.distance_bps,
            },
            SellPreviewKind::Ioc,
        ),
    };
    let plan = o.market.plan_sell(
        &inventory,
        now,
        POLICY,
        SellControls {
            base_size: &controls.base_size,
            hard_floor_usd: &controls.hard_floor_usd,
            order_policy,
        },
    )?;
    if D::parse(&plan.base_size)?
        .compare(D::parse(&o.context.product.base_max_size)?)?
        .is_gt()
        || D::parse(&plan.limit_notional_usd)?
            .compare(D::parse(&o.context.product.quote_max_size)?)?
            .is_gt()
    {
        return Err(failure("venue sell size limits exceeded"));
    }
    let spec = o.market.product.instrument_spec().map_err(err)?;
    let request = SellPreviewRequest::new(
        &spec,
        Quantity::new(plan.quantity_lots).map_err(err)?,
        PriceTicks::new(plan.limit_ticks).map_err(err)?,
        &controls.portfolio_id,
        kind,
    )
    .map_err(err)?;
    Ok(Candidate { plan, request })
}

pub fn validate_preview_start(
    controls: &Controls,
    o: &Observation,
    candidate: &Candidate,
    started: u64,
) -> Result<(), IntentError> {
    age(
        started,
        candidate.plan.observation_time_ms,
        POLICY.max_quote_age_ms,
    )?;
    let mut fresh = select(controls, o, started)?;
    fresh.plan.observation_time_ms = candidate.plan.observation_time_ms;
    if fresh.plan != candidate.plan
        || serde_json::to_value(fresh.request).map_err(err)?
            != serde_json::to_value(candidate.request()).map_err(err)?
    {
        return Err(failure("sell request changed before preview"));
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq, Serialize)]
struct Proceeds {
    estimated_average_price_usd: String,
    estimated_gross_usd: String,
    estimated_commission_usd: String,
    estimated_net_usd: String,
}

fn amount(value: Option<&str>) -> Result<D, IntentError> {
    D::parse(value.ok_or_else(|| failure("missing sell preview decimal"))?)
}

fn proceeds(
    plan: &OfflineSellPlan,
    kind: Kind,
    response: &SellPreviewResponse,
    max: &str,
) -> Result<Proceeds, IntentError> {
    let p = &response.preview;
    if !p.has_clean_preview() {
        return Err(failure("unclean sell preview"));
    }
    let size = amount(response.base_size.as_deref())?;
    let price = amount(response.est_average_filled_price.as_deref())?;
    let gross = amount(response.quote_size.as_deref())?;
    let net = amount(p.order_total.as_deref())?;
    let fee = amount(p.commission_total.as_deref())?;
    let limit = D::parse(&plan.limit_usd)?;
    // Conservative full-size contract. The venue docs expose these fields
    // but do not guarantee sell-specific total semantics. Only accept exact
    // gross = size * price and net + commission = gross.
    if size != D::parse(&plan.base_size)?
        || price.compare(limit)?.is_lt()
        || (kind == Kind::Passive && price != limit)
        || (kind == Kind::Ioc && price.compare(D::parse(&plan.bid_usd)?)?.is_gt())
        || gross.is_zero()
        || net.is_zero()
        || size.checked_mul(price)? != gross
        || net.checked_add(fee)? != gross
        || fee.compare(gross.checked_mul(D::parse("0.01")?)?)?.is_gt()
        || gross.compare(D::parse(max)?)?.is_gt()
    {
        return Err(failure(
            "sell preview size, price, proceeds or commission mismatch",
        ));
    }
    Ok(Proceeds {
        estimated_average_price_usd: price.to_string(),
        estimated_gross_usd: gross.to_string(),
        estimated_commission_usd: fee.to_string(),
        estimated_net_usd: net.to_string(),
    })
}

pub fn evaluate(c: &Capture) -> Result<Value, IntentError> {
    let selected = select(&c.controls, &c.initial, c.selected_at_ms)?;
    validate_preview_start(&c.controls, &c.initial, &selected, c.preview_started_at_ms)?;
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
    let initial = &c.initial;
    let final_o = &c.final_observation;
    let a = &initial.context;
    let b = &final_o.context;
    let old = &initial.market.book;
    let new = &final_o.market.book;
    if new.requested_at_ms < c.final_collection_started_at_ms
        || new.venue_time_ms <= old.venue_time_ms
        || new.received_at_ms <= old.received_at_ms
        || a.product != b.product
        || a.binding != b.binding
        || a.balances != b.balances
        || initial.account_id != final_o.account_id
        || initial.market.product != final_o.market.product
        || [
            (a.product_observed_at, b.product_observed_at),
            (a.permissions_observed_at, b.permissions_observed_at),
            (a.balances_observed_at, b.balances_observed_at),
        ]
        .iter()
        .any(|(old, new)| new <= old || *new < c.final_collection_started_at_ms / 1000)
    {
        return Err(failure(
            "independent final sell inventory or market observations missing or changed",
        ));
    }
    let final_candidate = select(&c.controls, final_o, c.finished_at_ms)?;
    let mut comparable = final_candidate.plan.clone();
    comparable.observation_time_ms = selected.plan.observation_time_ms;
    comparable.requested_at_ms = selected.plan.requested_at_ms;
    comparable.received_at_ms = selected.plan.received_at_ms;
    comparable.venue_time_ms = selected.plan.venue_time_ms;
    comparable.inventory_observed_at_ms = selected.plan.inventory_observed_at_ms;
    if comparable != selected.plan {
        return Err(failure(
            "sell market or plan changed; new diagnostic required",
        ));
    }
    let estimate = proceeds(
        selected.plan(),
        c.controls.kind,
        &c.response,
        &a.product.quote_max_size,
    )?;
    Ok(json!({
        "schema": SCHEMA,
        "capture": c,
        "initial_plan": selected.plan(),
        "preview_request": selected.request(),
        "final_plan": final_candidate.plan(),
        "estimate": estimate,
        "diagnostic_checks_passed": true,
        "preview_response_checks_passed": true,
        "venue_preview_verified": false,
        "settled_inventory_verified": false,
        "risk_approved": false,
        "reservation_created": false,
        "trading_authorized": false,
        "submission_requests": 0,
        "signature_verified": false,
    }))
}
