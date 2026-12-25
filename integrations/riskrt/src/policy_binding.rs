//! Offline-only binding of configurable passive plans to durable risk approvals.
//!
//! No transport, claim, authenticated preview, ledger posting, or release is
//! performed here. Use only a segregated synthetic journal and lock directory.

mod proposal;

pub use proposal::{OfflinePolicyProposal, ProposalInputs};

use std::error::Error;

use pauli_intent::budget::FEE_BUFFER_BPS;
use pauli_intent::market::passive::PassiveSnapshot;
use pauli_submit::account_lock::PortfolioLease;
use riskrt_crypto::approval::{ApprovalRecord, ApprovalState};
use riskrt_crypto::{Policy, Snapshot, assess_spot};
use riskrt_pauli::durable::DurableReviewer;
use riskrt_pauli::{ReviewContext, ReviewPurpose, normalize_intent};
use serde_json::{Value, json};

fn check_scope(
    proposal: &OfflinePolicyProposal,
    reviewer: &DurableReviewer,
    lease: &PortfolioLease,
) -> Result<(), Box<dyn Error>> {
    let portfolio = proposal.intent.identity().portfolio_id();
    if reviewer.is_poisoned()
        || reviewer.registry().portfolio_id() != portfolio
        || lease.portfolio_id() != portfolio
    {
        return Err("portfolio mismatch or unhealthy risk journal".into());
    }
    Ok(())
}

fn check_economics(
    proposal: &OfflinePolicyProposal,
    policy: &Policy,
    snapshot: &Snapshot,
    now: u64,
) -> Result<(), Box<dyn Error>> {
    let portfolio = proposal.intent.identity().portfolio_id();
    if policy.portfolio_id != portfolio
        || snapshot.portfolio_id != portfolio
        || u64::from(policy.fee_buffer_bps) != FEE_BUFFER_BPS
    {
        return Err("portfolio or modeled fee policy mismatch".into());
    }
    let assessed = assess_spot(policy, snapshot, &normalize_intent(&proposal.intent)?, now)?;
    if assessed.limit_notional_cents != u128::from(proposal.plan.rounded_notional_cents)
        || assessed.required_usd_cents != u128::from(proposal.plan.modeled_total_reserve_cents)
        || assessed.required_usd_cents > u128::from(proposal.plan.modeled_budget_cents)
    {
        return Err("risk cash requirement differs from immutable plan".into());
    }
    Ok(())
}

fn linked<'a>(
    proposal: &OfflinePolicyProposal,
    reviewer: &'a DurableReviewer,
    lease: &PortfolioLease,
) -> Result<&'a ApprovalRecord, Box<dyn Error>> {
    check_scope(proposal, reviewer, lease)?;
    let record = reviewer
        .registry()
        .get(proposal.approval_id.as_str())
        .ok_or("durable approval not found")?;
    let intent = &proposal.intent;
    if record.approval_id() != proposal.approval_id.as_str()
        || record.client_order_id() != intent.order().client_order_id().as_str()
        || record.fingerprint() != proposal.fingerprint()
        || record.request().proposal_id != proposal.binding_id()
        || record.request().leg_id != intent.identity().leg_id().as_str()
        || record.request().requested_expires_at != proposal.valid_until
        || record.order() != &normalize_intent(intent)?
        || record.issued_at() < proposal.plan.observation_time_ms / 1000
        || record.expires_at() > proposal.valid_until
        || record.assessment().limit_notional_cents
            != u128::from(proposal.plan.rounded_notional_cents)
        || record.reservation().reserved_usd_cents()
            != u128::from(proposal.plan.modeled_total_reserve_cents)
    {
        return Err("durable approval differs from immutable policy proposal".into());
    }
    Ok(record)
}

/// Inspect the active reservation without changing state, including after restart
/// and expiry. A consumed hold is deliberately retained. Terminal records are
/// outside this narrow report's scope. No global journal sequence is included,
/// so unrelated journal progress cannot alter the receipt.
pub fn inspect(
    proposal: &OfflinePolicyProposal,
    reviewer: &DurableReviewer,
    lease: &PortfolioLease,
) -> Result<Value, Box<dyn Error>> {
    let record = linked(proposal, reviewer, lease)?;
    let (state, consumed_at) = match record.state() {
        ApprovalState::Reserved => ("Reserved", None),
        ApprovalState::Consumed { at } => ("Consumed", Some(at)),
        _ => return Err("approval is not an active reservation".into()),
    };
    Ok(json!({
        "schema": "pauli.offline-passive-risk-receipt.v1",
        "mode": "OfflineOnly",
        "binding_id": proposal.binding_id(),
        "intent_fingerprint": proposal.fingerprint(),
        "portfolio_id": proposal.intent.identity().portfolio_id(),
        "approval_id": record.approval_id(),
        "client_order_id": record.client_order_id(),
        "leg_id": record.request().leg_id,
        "risk_policy_version": record.assessment().policy_version,
        "risk_snapshot_version": record.assessment().snapshot_version,
        "risk_state": state,
        "issued_at": record.issued_at(),
        "expires_at": record.expires_at(),
        "consumed_at": consumed_at,
        "reserved_usd_cents": proposal.plan.modeled_total_reserve_cents,
        "plan": proposal.plan(),
        "hold_retained": true,
        "venue_preview_verified": false,
        "trading_authorized": false,
        "submission_requests": 0,
        "ledger_postings": 0,
        "reservation_releases": 0,
    }))
}

/// Exact preflight, then one durable reservation. A duplicate is a refusal,
/// not a request to generate another approval or order identity.
pub fn reserve(
    proposal: &OfflinePolicyProposal,
    reviewer: &mut DurableReviewer,
    lease: &PortfolioLease,
    policy: &Policy,
    snapshot: &Snapshot,
    now_ms: u64,
) -> Result<Value, Box<dyn Error>> {
    check_scope(proposal, reviewer, lease)?;
    let now = proposal.check_clock(now_ms)?;
    proposal.check_market(&proposal.original, now_ms)?;
    check_economics(proposal, policy, snapshot, now)?;
    reviewer.reserve(
        policy,
        snapshot,
        ReviewContext {
            purpose: ReviewPurpose::StandaloneSpot,
            proposal_id: proposal.binding_id(),
            leg_id: proposal.intent.identity().leg_id().as_str(),
            valid_until: proposal.valid_until,
            approval_ttl_seconds: proposal.valid_until - now,
        },
        &proposal.intent,
        proposal.approval_id.clone(),
        now,
    )?;
    inspect(proposal, reviewer, lease)
}

/// Consume only with newer market evidence and the unchanged risk evidence.
/// The prepared object is discarded: it is never returned or sent. A failure
/// after a durable transition requires inspection, not automatic repetition.
pub fn consume(
    proposal: &OfflinePolicyProposal,
    reviewer: &mut DurableReviewer,
    lease: &PortfolioLease,
    policy: &Policy,
    snapshot: &Snapshot,
    fresh: &PassiveSnapshot,
    now_ms: u64,
) -> Result<Value, Box<dyn Error>> {
    let now = proposal.check_clock(now_ms)?;
    let record = linked(proposal, reviewer, lease)?;
    if record.state() != ApprovalState::Reserved || record.is_expired(now) {
        return Err("approval is not reserved and unexpired".into());
    }
    // Seconds are the risk journal's clock resolution. Demand a request in a
    // strictly later second, plus a newer venue observation, to avoid
    // accidentally treating the original observation as a fresh check.
    if fresh.book.requested_at_ms / 1000 <= record.issued_at()
        || fresh.book.requested_at_ms <= proposal.plan.observation_time_ms
        || fresh.book.venue_time_ms <= proposal.original.book.venue_time_ms
        || fresh.book.received_at_ms <= proposal.original.book.received_at_ms
    {
        return Err("fresh independent market observation required".into());
    }
    proposal.check_market(fresh, now_ms)?;
    check_economics(proposal, policy, snapshot, now)?;
    let prepared = reviewer.prepare_and_consume(
        &proposal.approval_id,
        &proposal.intent,
        policy,
        snapshot,
        &proposal.limits,
        now,
    )?;
    if prepared.prepared.quote_scale() != 2
        || prepared.prepared.notional_quote_atoms() != proposal.plan.rounded_notional_cents
    {
        return Err("durable consumption requires inspection: prepared notional mismatch".into());
    }
    drop(prepared);
    inspect(proposal, reviewer, lease)
}
