//! Fixture-only IOC reservation and consumption, with no prepared order,
//! transport, live authority, posting, or release.
pub mod admission;
mod proposal;
pub mod simulation;
pub use proposal::{IocProposal, IocProposalInputs};

use pauli_intent::budget::FEE_BUFFER_BPS;
use pauli_intent::market::ioc::Snapshot as MarketSnapshot;
use pauli_submit::account_lock::PortfolioLease;
use riskrt_crypto::approval::{ApprovalRecord, ApprovalState};
use riskrt_crypto::{Policy, Snapshot, assess_spot};
use riskrt_pauli::durable::DurableReviewer;
pub use riskrt_pauli::durable::ioc_fixture::IOC_FIXTURE_PORTFOLIO;
use riskrt_pauli::durable::ioc_fixture::normalize_ioc_fixture;
use riskrt_pauli::{ReviewContext, ReviewPurpose};
use serde_json::{Value, json};
use std::error::Error;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn scope(reviewer: &DurableReviewer, lease: &PortfolioLease) -> Result<()> {
    if reviewer.is_poisoned()
        || reviewer.registry().portfolio_id() != IOC_FIXTURE_PORTFOLIO
        || lease.portfolio_id() != IOC_FIXTURE_PORTFOLIO
    {
        return Err("IOC fixture scope mismatch or unhealthy journal".into());
    }
    Ok(())
}

fn economics(p: &IocProposal, policy: &Policy, snapshot: &Snapshot, now: u64) -> Result<()> {
    if policy.portfolio_id != IOC_FIXTURE_PORTFOLIO
        || snapshot.portfolio_id != IOC_FIXTURE_PORTFOLIO
        || u64::from(policy.fee_buffer_bps) != FEE_BUFFER_BPS
    {
        return Err("IOC risk scope or modeled fee policy mismatch".into());
    }
    let assessed = assess_spot(policy, snapshot, &normalize_ioc_fixture(&p.intent)?, now)?;
    if assessed.limit_notional_cents != u128::from(p.plan.rounded_notional_cents)
        || assessed.required_usd_cents != u128::from(p.plan.modeled_total_reserve_cents)
        || assessed.required_usd_cents > u128::from(p.plan.modeled_budget_cents)
    {
        return Err("IOC risk requirement differs from immutable plan".into());
    }
    Ok(())
}

fn linked<'a>(
    p: &IocProposal,
    reviewer: &'a DurableReviewer,
    lease: &PortfolioLease,
) -> Result<&'a ApprovalRecord> {
    scope(reviewer, lease)?;
    let r = reviewer
        .registry()
        .get(p.approval_id.as_str())
        .ok_or("IOC approval not found")?;
    if r.approval_id() != p.approval_id.as_str()
        || r.client_order_id() != p.intent.order().client_order_id().as_str()
        || r.fingerprint() != p.fingerprint()
        || r.request().proposal_id != p.binding_id()
        || r.request().leg_id != p.intent.identity().leg_id().as_str()
        || r.request().requested_expires_at != p.valid_until
        || r.issued_at() < p.plan.observation_time_ms / 1000
        || r.expires_at() > p.valid_until
        || r.order() != &normalize_ioc_fixture(&p.intent)?
        || r.assessment().limit_notional_cents != u128::from(p.plan.rounded_notional_cents)
        || r.reservation().reserved_usd_cents() != u128::from(p.plan.modeled_total_reserve_cents)
    {
        return Err("IOC durable record differs from immutable proposal".into());
    }
    Ok(r)
}

/// Read-only stable receipt, even after expiry. It is not completion evidence.
pub fn inspect(
    p: &IocProposal,
    reviewer: &DurableReviewer,
    lease: &PortfolioLease,
) -> Result<Value> {
    let r = linked(p, reviewer, lease)?;
    let (state, consumed_at) = match r.state() {
        ApprovalState::Reserved => ("Reserved", None),
        ApprovalState::Consumed { at } => ("Consumed", Some(at)),
        _ => return Err("IOC approval is not an active reservation".into()),
    };
    Ok(json!({
        "schema": "pauli.fixture-ioc-risk-receipt.v1",
        "mode": "OfflineOnly",
        "binding_id": p.binding_id(), "intent_fingerprint": p.fingerprint(),
        "portfolio_id": IOC_FIXTURE_PORTFOLIO,
        "approval_id": r.approval_id(), "client_order_id": r.client_order_id(),
        "leg_id": r.request().leg_id,
        "risk_policy_version": r.assessment().policy_version,
        "risk_snapshot_version": r.assessment().snapshot_version,
        "risk_state": state, "issued_at": r.issued_at(),
        "expires_at": r.expires_at(), "consumed_at": consumed_at,
        "reserved_usd_cents": p.plan.modeled_total_reserve_cents,
        "plan": p.plan(), "hold_retained": true,
        "venue_preview_verified": false, "trading_authorized": false,
        "submission_requests": 0, "ledger_postings": 0, "reservation_releases": 0,
    }))
}

pub fn reserve(
    p: &IocProposal,
    reviewer: &mut DurableReviewer,
    lease: &PortfolioLease,
    policy: &Policy,
    snapshot: &Snapshot,
    now_ms: u64,
) -> Result<Value> {
    scope(reviewer, lease)?;
    let now = p.check_clock(now_ms)?;
    p.check_market(&p.original, now_ms)?;
    economics(p, policy, snapshot, now)?;
    reviewer.reserve_ioc_fixture(
        policy,
        snapshot,
        ReviewContext {
            purpose: ReviewPurpose::StandaloneSpot,
            proposal_id: p.binding_id(),
            leg_id: p.intent.identity().leg_id().as_str(),
            valid_until: p.valid_until,
            approval_ttl_seconds: p.valid_until - now,
        },
        &p.intent,
        p.approval_id.clone(),
        now,
    )?;
    inspect(p, reviewer, lease)
}

/// New observations must follow issuance. Any price move is a refusal.
/// The durable transition retains the hold; no order is prepared or sent.
pub fn consume(
    p: &IocProposal,
    reviewer: &mut DurableReviewer,
    lease: &PortfolioLease,
    policy: &Policy,
    snapshot: &Snapshot,
    fresh: &MarketSnapshot,
    now_ms: u64,
) -> Result<Value> {
    let now = p.check_clock(now_ms)?;
    let r = linked(p, reviewer, lease)?;
    if r.state() != ApprovalState::Reserved || r.is_expired(now) {
        return Err("IOC approval is not reserved and unexpired".into());
    }
    if fresh.book.requested_at_ms / 1000 <= r.issued_at()
        || fresh.book.requested_at_ms <= p.plan.observation_time_ms
        || fresh.book.venue_time_ms <= p.original.book.venue_time_ms
        || fresh.book.received_at_ms <= p.original.book.received_at_ms
    {
        return Err("IOC requires fresh independent market observation".into());
    }
    p.check_market(fresh, now_ms)?;
    economics(p, policy, snapshot, now)?;
    reviewer.consume_ioc_fixture(&p.approval_id, &p.intent, policy, snapshot, now)?;
    inspect(p, reviewer, lease)
}
