//! Configurable BTC-USD marketable IOC View-only preview and replayable diagnostic evidence.
//!
//! No simulated approval, order intent, client order ID, reservation or
//! transport for submission. Evidence is content-addressed, not signed.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

use pauli_coinbase::authenticated::ioc::{IocPreviewRequest, IocResponse};
use pauli_core::{PriceTicks, Quantity};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::budget::{FEE_BUFFER_BPS, OfflineBudget};
use crate::context::PreflightContext;
use crate::decimal::ExactDecimal as D;
use crate::market::MarketPolicy;
use crate::market::ioc::Snapshot;
use crate::market::ioc_policy::OfflineIocBuyPlan;
use crate::{IntentError, failure};

const SCHEMA: &str = "pauli.ioc-preview-diagnostic.v1";
const MAX_BYTES: u64 = 1024 * 1024;
pub const MAX_WINDOW_MS: u64 = 15_000;
pub const POLICY: MarketPolicy = MarketPolicy {
    max_quote_age_ms: 5_000,
    max_round_trip_ms: 5_000,
    max_future_skew_ms: 2_000,
    max_spread_basis_points: 10,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Controls {
    pub portfolio_id: String,
    pub budget_usd: String,
    pub slippage_bps: u16,
    pub ceiling_usd: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum Source {
    Fixture,
    ViewOnlyObservation,
}

/// A caller assertion of provenance, not proof of authenticated collection.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    pub source: Source,
    pub controls: Controls,
    pub initial_context: PreflightContext,
    pub initial_market: Snapshot,
    pub selected_at_ms: u64,
    pub preview_started_at_ms: u64,
    pub preview_finished_at_ms: u64,
    pub response: IocResponse,
    pub final_collection_started_at_ms: u64,
    pub final_context: PreflightContext,
    pub final_market: Snapshot,
    pub finished_at_ms: u64,
}

pub struct Candidate {
    plan: OfflineIocBuyPlan,
    request: IocPreviewRequest,
}

impl Candidate {
    pub fn plan(&self) -> &OfflineIocBuyPlan {
        &self.plan
    }

    pub fn request(&self) -> &IocPreviewRequest {
        &self.request
    }
}

fn err(e: impl std::fmt::Display) -> IntentError {
    failure(e.to_string())
}

fn cents(n: u64) -> Result<D, IntentError> {
    D::parse(&format!("{}.{:02}", n / 100, n % 100))
}

fn age(now: u64, then: u64, max: u64) -> Result<(), IntentError> {
    if now.checked_sub(then).is_none_or(|elapsed| elapsed > max) {
        return Err(failure("timestamp is stale, reversed or in the future"));
    }
    Ok(())
}

fn account(
    controls: &Controls,
    context: &PreflightContext,
    snapshot: &Snapshot,
    plan: &OfflineIocBuyPlan,
    now: u64,
) -> Result<(), IntentError> {
    for observed in [
        context.product_observed_at,
        context.permissions_observed_at,
        context.balances_observed_at,
    ] {
        age(now / 1000, observed, MAX_WINDOW_MS / 1000)?;
    }
    let [cash] = context.balances.as_slice() else {
        return Err(failure("expected exactly one scoped USD account"));
    };
    let p = &context.product;
    let q = &snapshot.product;
    let b = &context.binding;
    if !b.can_view
        || b.can_trade
        || b.can_transfer
        || b.portfolio_id != controls.portfolio_id
        || cash.portfolio_id != controls.portfolio_id
        || cash.currency != "USD"
        || p.product_id != "BTC-USD"
        || p.base_currency != "BTC"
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
    {
        return Err(failure("scope, permissions or product rules mismatch"));
    }
    let _held = D::parse(&cash.held)?;
    if D::parse(&cash.available)?
        .compare(cents(plan.modeled_total_reserve_cents)?)?
        .is_lt()
        || D::parse(&plan.base_size)?
            .compare(D::parse(&p.base_max_size)?)?
            .is_gt()
        || D::parse(&plan.limit_notional_usd)?
            .compare(D::parse(&p.quote_max_size)?)?
            .is_gt()
    {
        return Err(failure("modeled cash or venue size limits exceeded"));
    }
    Ok(())
}

/// Builds only a restricted preview request. OfflineBudget remains distinct
/// from the $25 PilotBudget and cannot be converted into it.
pub fn select(
    controls: &Controls,
    context: &PreflightContext,
    market: &Snapshot,
    now: u64,
) -> Result<Candidate, IntentError> {
    let plan = market.plan_offline(
        now,
        POLICY,
        OfflineBudget::from_usd(&controls.budget_usd)?,
        controls.slippage_bps,
        &controls.ceiling_usd,
    )?;
    account(controls, context, market, &plan, now)?;
    let spec = market.product.instrument_spec().map_err(err)?;
    let price = PriceTicks::new(plan.limit_ticks).map_err(err)?;
    let quantity = Quantity::new(plan.quantity_lots).map_err(err)?;
    let request =
        IocPreviewRequest::new(&spec, quantity, price, &controls.portfolio_id).map_err(err)?;
    Ok(Candidate { plan, request })
}

fn validate_cost(plan: &OfflineIocBuyPlan, response: &IocResponse) -> Result<(), IntentError> {
    let p = &response.preview;
    if !p.has_clean_preview() {
        return Err(failure("unclean venue preview"));
    }
    let size = D::parse(
        response
            .base_size
            .as_deref()
            .ok_or_else(|| failure("missing base size"))?,
    )?;
    let total = D::parse(
        p.order_total
            .as_deref()
            .ok_or_else(|| failure("missing total"))?,
    )?;
    let fee = D::parse(
        p.commission_total
            .as_deref()
            .ok_or_else(|| failure("missing commission"))?,
    )?;
    let gross = D::parse(&plan.limit_notional_usd)?;
    // IOC estimates can be below worst-limit gross. Never treat the
    // estimated total as the risk reserve or as evidence of execution.
    let gross_plus_fee = gross.checked_add(fee)?;
    if size != D::parse(&plan.base_size)?
        || total.is_zero()
        || fee.compare(total)?.is_ge()
        || total.compare(gross_plus_fee)?.is_gt()
        || total
            .compare(cents(plan.modeled_total_reserve_cents)?)?
            .is_gt()
        || total.compare(cents(plan.modeled_budget_cents)?)?.is_gt()
        || gross_plus_fee
            .compare(gross.with_buffer(FEE_BUFFER_BPS as u32)?)?
            .is_gt()
    {
        return Err(failure(
            "preview size, estimated total or fee bound mismatch",
        ));
    }
    let price = D::parse(
        response
            .est_average_filled_price
            .as_deref()
            .ok_or_else(|| failure("missing estimated average price"))?,
    )?;
    // This diagnostic requires an internally consistent full-size estimate.
    // Rounded or partial estimates need a separate reviewed contract.
    if price.is_zero()
        || price.compare(D::parse(&plan.limit_usd)?)?.is_gt()
        || size.checked_mul(price)?.checked_add(fee)? != total
    {
        return Err(failure(
            "estimated price or full-size estimate does not reconcile",
        ));
    }
    Ok(())
}

/// Check the original quote at the actual preview start, before any POST.
pub fn validate_preview_start(
    controls: &Controls,
    context: &PreflightContext,
    market: &Snapshot,
    candidate: &Candidate,
    started: u64,
) -> Result<(), IntentError> {
    age(
        started,
        candidate.plan.observation_time_ms,
        POLICY.max_quote_age_ms,
    )?;
    let mut current = select(controls, context, market, started)?;
    current.plan.observation_time_ms = candidate.plan.observation_time_ms;
    if current.plan != candidate.plan
        || serde_json::to_value(current.request()).map_err(err)?
            != serde_json::to_value(candidate.request()).map_err(err)?
    {
        return Err(failure(
            "preview request changed before calling preview endpoint",
        ));
    }
    Ok(())
}

/// Recompute the plan and every diagnostic check from retained inputs.
/// The same bid and ask must be independently observed after the preview.
/// An estimate is not a fill; a changed book is refused, never repriced.
pub fn evaluate(c: &Capture) -> Result<Value, IntentError> {
    let selected = select(
        &c.controls,
        &c.initial_context,
        &c.initial_market,
        c.selected_at_ms,
    )?;
    validate_preview_start(
        &c.controls,
        &c.initial_context,
        &c.initial_market,
        &selected,
        c.preview_started_at_ms,
    )?;
    age(
        c.preview_finished_at_ms,
        c.preview_started_at_ms,
        POLICY.max_round_trip_ms,
    )?;
    age(c.finished_at_ms, c.selected_at_ms, MAX_WINDOW_MS)?;
    age(c.finished_at_ms, c.preview_finished_at_ms, MAX_WINDOW_MS)?;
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
    if c.final_market.book.requested_at_ms < c.final_collection_started_at_ms
        || c.final_market.book.venue_time_ms <= c.initial_market.book.venue_time_ms
        || c.final_market.book.received_at_ms <= c.initial_market.book.received_at_ms
        || c.final_market.product != c.initial_market.product
        || c.final_context.product != c.initial_context.product
        || c.final_context.binding != c.initial_context.binding
        || [
            c.final_context.product_observed_at,
            c.final_context.permissions_observed_at,
            c.final_context.balances_observed_at,
        ]
        .iter()
        .any(|t| *t < c.final_collection_started_at_ms / 1000)
    {
        return Err(failure(
            "missing independent final observations or product/scope changed",
        ));
    }
    validate_cost(selected.plan(), &c.response)?;
    account(
        &c.controls,
        &c.final_context,
        &c.final_market,
        selected.plan(),
        c.finished_at_ms,
    )?;
    let bound = c.final_market.plan_offline(
        c.finished_at_ms,
        POLICY,
        OfflineBudget::from_usd(&c.controls.budget_usd)?,
        c.controls.slippage_bps,
        &c.controls.ceiling_usd,
    )?;
    if selected.plan.bid_usd != bound.bid_usd
        || selected.plan.ask_usd != bound.ask_usd
        || selected.plan.limit_ticks != bound.limit_ticks
        || selected.plan.quantity_lots != bound.quantity_lots
        || selected.plan.modeled_total_reserve_cents != bound.modeled_total_reserve_cents
    {
        return Err(failure("IOC book or plan changed; new diagnostic required"));
    }
    Ok(json!({
        "schema": SCHEMA,
        "capture": c,
        "initial_plan": selected.plan(),
        "preview_request": selected.request(),
        "final_plan": bound,
        "venue_preview_verified": false,
        "preview_response_checks_passed": true,
        "diagnostic_checks_passed": true,
        "risk_approved": false,
        "reservation_created": false,
        "trading_authorized": false,
        "submission_requests": 0,
        "signature_verified": false,
    }))
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    sha256: String,
    record: Value,
}

fn digest(value: &Value) -> Result<String, IntentError> {
    let bytes = serde_json::to_vec(value).map_err(err)?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

/// Publish only a passing diagnostic. A partial write is inconclusive and
/// must not be overwritten. The caller supplies an unused private path.
pub fn save(path: &Path, capture: &Capture) -> Result<String, IntentError> {
    let record = evaluate(capture)?;
    let sha256 = digest(&record)?;
    let bytes = serde_json::to_vec_pretty(&Envelope {
        sha256: sha256.clone(),
        record,
    })
    .map_err(err)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(failure("diagnostic exceeds evidence size limit"));
    }
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path).map_err(err)?;
    file.write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(err)?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    File::open(parent).and_then(|f| f.sync_all()).map_err(err)?;
    if verify(path)? != sha256 {
        return Err(failure("published diagnostic verification mismatch"));
    }
    Ok(sha256)
}

/// Read-only replay. A content digest is not a signature or proof that the
/// caller obtained observations over an authenticated connection.
pub fn verify(path: &Path) -> Result<String, IntentError> {
    Ok(load_verified(path)?.sha256)
}

/// Integrity-checked observations, not authenticated venue evidence.
pub struct VerifiedDiagnostic {
    sha256: String,
    capture: Capture,
}

impl VerifiedDiagnostic {
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
    pub fn capture(&self) -> &Capture {
        &self.capture
    }
}

pub fn load_verified(path: &Path) -> Result<VerifiedDiagnostic, IntentError> {
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(err)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(failure("diagnostic exceeds evidence size limit"));
    }
    let envelope: Envelope = serde_json::from_slice(&bytes).map_err(err)?;
    let capture: Capture = serde_json::from_value(
        envelope
            .record
            .get("capture")
            .ok_or_else(|| failure("missing capture"))?
            .clone(),
    )
    .map_err(err)?;
    if digest(&envelope.record)? != envelope.sha256 || evaluate(&capture)? != envelope.record {
        return Err(failure("diagnostic digest or replay mismatch"));
    }
    Ok(VerifiedDiagnostic {
        sha256: envelope.sha256,
        capture,
    })
}
