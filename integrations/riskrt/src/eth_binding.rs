//! ETH-only synthetic reservation binding. No submission, posting or release.
pub mod admission;
mod proposal;
pub mod simulation;
pub use proposal::{Controls, Inputs, Proposal};
pub use riskrt_pauli::durable::eth_fixture::ETH_FIXTURE_PORTFOLIO;

use pauli_core::Side;
use pauli_intent::{
    budget::FEE_BUFFER_BPS,
    market::{ioc::Snapshot as Market, sell::InventoryObservation},
};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_crypto::{
    Asset, Policy, Snapshot,
    approval::{ApprovalRecord, ApprovalState},
    assess_spot,
};
use riskrt_pauli::{
    ReviewContext, ReviewPurpose,
    durable::{DurableReviewer, eth_fixture::normalize_eth_fixture},
};
use serde_json::{Value, json};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn scope(reviewer: &DurableReviewer, lease: &PortfolioLease) -> Result<()> {
    if reviewer.is_poisoned()
        || reviewer.registry().portfolio_id() != ETH_FIXTURE_PORTFOLIO
        || lease.portfolio_id() != ETH_FIXTURE_PORTFOLIO
    {
        return Err("ETH fixture journal or lease mismatch".into());
    }
    Ok(())
}

fn projected(p: &Proposal) -> Result<u64> {
    let e = &p.economics;
    match e.side {
        Side::Buy => e.settled.checked_add(e.lots),
        Side::Sell => e.settled.checked_sub(e.lots),
    }
    .ok_or_else(|| "projected ETH inventory overflow".into())
}

fn economics(p: &Proposal, policy: &Policy, snapshot: &Snapshot, now: u64) -> Result<()> {
    if policy.portfolio_id != ETH_FIXTURE_PORTFOLIO
        || snapshot.portfolio_id != ETH_FIXTURE_PORTFOLIO
        || u64::from(policy.fee_buffer_bps) != FEE_BUFFER_BPS
        || snapshot.observed_at != p.inventory.observed_at_ms / 1000
    {
        return Err("ETH risk scope, fee policy or observation time mismatch".into());
    }
    let eth = snapshot
        .assets
        .get(&Asset::Eth)
        .ok_or("ETH inventory missing")?;
    let e = &p.economics;
    if eth.position_lots != e.settled || eth.available_lots != e.available {
        return Err("ETH risk inventory differs from exact observation".into());
    }
    let assessed = assess_spot(policy, snapshot, &normalize_eth_fixture(&p.intent)?, now)?;
    if assessed.limit_notional_cents != e.notional
        || assessed.required_usd_cents != e.cash
        || assessed.projected_position_lots != projected(p)?
    {
        return Err("ETH planner and risk economics disagree".into());
    }
    Ok(())
}

fn linked<'a>(
    p: &Proposal,
    reviewer: &'a DurableReviewer,
    lease: &PortfolioLease,
) -> Result<&'a ApprovalRecord> {
    scope(reviewer, lease)?;
    let r = reviewer
        .registry()
        .active()
        .ok_or("ETH active reservation missing")?;
    let e = &p.economics;
    let h = r.reservation();
    if r.approval_id() != p.approval_id.as_str()
        || r.client_order_id() != p.intent.order().client_order_id().as_str()
        || r.fingerprint() != p.fingerprint()
        || r.request().proposal_id != p.binding_id()
        || r.request().leg_id != p.intent.identity().leg_id().as_str()
        || r.request().requested_expires_at != p.valid_until
        || r.issued_at() < p.observed / 1000
        || r.expires_at() > p.valid_until
        || r.order() != &normalize_eth_fixture(&p.intent)?
        || h.asset() != Asset::Eth
        || h.reserved_usd_cents() != e.cash
        || h.reserved_sell_lots() != if e.side == Side::Sell { e.lots } else { 0 }
        || h.pending_buy_lots() != if e.side == Side::Buy { e.lots } else { 0 }
        || r.assessment().limit_notional_cents != e.notional
        || r.assessment().projected_position_lots != projected(p)?
    {
        return Err("ETH durable record differs from immutable proposal".into());
    }
    Ok(r)
}

/// Pure inspection; consumption is not settlement or a send permit.
pub fn inspect(p: &Proposal, reviewer: &DurableReviewer, lease: &PortfolioLease) -> Result<Value> {
    let r = linked(p, reviewer, lease)?;
    let (state, consumed_at) = match r.state() {
        ApprovalState::Reserved => ("Reserved", None),
        ApprovalState::Consumed { at } => ("Consumed", Some(at)),
        _ => return Err("ETH approval is not active".into()),
    };
    Ok(json!({
        "schema": "pauli.eth-fixture-risk-receipt.v1", "mode": "OfflineOnly", "product_id": "ETH-USD",
        "portfolio_id": ETH_FIXTURE_PORTFOLIO, "binding_id": p.binding_id(), "intent_fingerprint": p.fingerprint(),
        "approval_id": r.approval_id(), "client_order_id": r.client_order_id(), "risk_state": state,
        "issued_at": r.issued_at(), "expires_at": r.expires_at(), "consumed_at": consumed_at,
        "policy_version": r.assessment().policy_version, "snapshot_version": r.assessment().snapshot_version,
        "reserved_usd_cents": r.reservation().reserved_usd_cents(),
        "reserved_sell_lots": r.reservation().reserved_sell_lots(),
        "pending_buy_lots": r.reservation().pending_buy_lots(),
        "limit_notional_cents": r.assessment().limit_notional_cents,
        "projected_position_lots": r.assessment().projected_position_lots,
        "plan": p.plan(), "hold_retained": true, "venue_preview_verified": false,
        "trading_authorized": false, "submission_requests": 0, "ledger_postings": 0, "reservation_releases": 0,
    }))
}

pub fn reserve(
    p: &Proposal,
    reviewer: &mut DurableReviewer,
    lease: &PortfolioLease,
    policy: &Policy,
    snapshot: &Snapshot,
    now_ms: u64,
) -> Result<Value> {
    if p.review.is_some() {
        return Err("preview-bound ETH reservation requires admission wrapper".into());
    }
    reserve_inner(p, reviewer, lease, policy, snapshot, now_ms)
}

fn reserve_inner(
    p: &Proposal,
    reviewer: &mut DurableReviewer,
    lease: &PortfolioLease,
    policy: &Policy,
    snapshot: &Snapshot,
    now_ms: u64,
) -> Result<Value> {
    scope(reviewer, lease)?;
    let now = p.clock(now_ms)?;
    p.revalidate(&p.original, &p.inventory, now_ms)?;
    economics(p, policy, snapshot, now)?;
    reviewer.reserve_eth_fixture(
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

pub struct FreshEvidence<'a> {
    pub market: &'a Market,
    pub inventory: &'a InventoryObservation,
    pub now_ms: u64,
}

/// Independently refreshed book and balances; exact prior risk evidence
/// must still be valid. A changed observation never silently reprices.
pub fn consume(
    p: &Proposal,
    reviewer: &mut DurableReviewer,
    lease: &PortfolioLease,
    policy: &Policy,
    snapshot: &Snapshot,
    fresh: FreshEvidence<'_>,
) -> Result<Value> {
    if p.review.is_some() {
        return Err("preview-bound ETH consumption requires admission wrapper".into());
    }
    consume_inner(p, reviewer, lease, policy, snapshot, fresh)
}

fn consume_inner(
    p: &Proposal,
    reviewer: &mut DurableReviewer,
    lease: &PortfolioLease,
    policy: &Policy,
    snapshot: &Snapshot,
    fresh: FreshEvidence<'_>,
) -> Result<Value> {
    let now = p.clock(fresh.now_ms)?;
    let r = linked(p, reviewer, lease)?;
    let b = &fresh.market.book;
    if r.state() != ApprovalState::Reserved
        || r.is_expired(now)
        || b.requested_at_ms / 1000 <= r.issued_at()
        || b.requested_at_ms <= p.observed
        || b.venue_time_ms <= p.original.book.venue_time_ms
        || b.received_at_ms <= p.original.book.received_at_ms
        || fresh.inventory.observed_at_ms / 1000 <= r.issued_at()
        || fresh.inventory.observed_at_ms <= p.inventory.observed_at_ms
    {
        return Err("ETH requires unexpired approval and new observations".into());
    }
    p.revalidate(fresh.market, fresh.inventory, fresh.now_ms)?;
    economics(p, policy, snapshot, now)?;
    reviewer.consume_eth_fixture(&p.approval_id, &p.intent, policy, snapshot, now)?;
    inspect(p, reviewer, lease)
}
