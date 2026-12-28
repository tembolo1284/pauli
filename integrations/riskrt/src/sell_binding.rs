//! Offline-only fixture sell binding. One active hold per synthetic portfolio.
//! No transport, prepared order, live authority, posting or release.
pub mod admission;
mod proposal;
pub mod simulation;
pub use proposal::{SellProposal, SellProposalInputs};
pub use riskrt_pauli::durable::sell_fixture::SELL_FIXTURE_PORTFOLIO;

use pauli_intent::budget::FEE_BUFFER_BPS;
use pauli_intent::market::{ioc::Snapshot as MarketSnapshot, sell::InventoryObservation};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_crypto::approval::{ApprovalRecord, ApprovalState};
use riskrt_crypto::{Asset, Policy, Snapshot, assess_spot};
use riskrt_pauli::durable::DurableReviewer;
use riskrt_pauli::durable::sell_fixture::normalize_sell_fixture;
use riskrt_pauli::{ReviewContext, ReviewPurpose};
use serde_json::{Value, json};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn scope(reviewer: &DurableReviewer, lease: &PortfolioLease) -> Result<()> {
    if reviewer.is_poisoned()
        || reviewer.registry().portfolio_id() != SELL_FIXTURE_PORTFOLIO
        || lease.portfolio_id() != SELL_FIXTURE_PORTFOLIO
    {
        return Err("wrong sell fixture scope or unhealthy journal".into());
    }
    Ok(())
}

fn notional_cents(p: &SellProposal) -> u128 {
    (u128::from(p.plan.quantity_lots) * u128::from(p.plan.limit_ticks)).div_ceil(100_000_000)
}

fn economics(p: &SellProposal, policy: &Policy, snapshot: &Snapshot, now: u64) -> Result<()> {
    if policy.portfolio_id != SELL_FIXTURE_PORTFOLIO
        || snapshot.portfolio_id != SELL_FIXTURE_PORTFOLIO
        || u64::from(policy.fee_buffer_bps) != FEE_BUFFER_BPS
        || snapshot.observed_at != p.inventory.observed_at_ms / 1000
    {
        return Err("sell risk scope, evidence time or fee policy mismatch".into());
    }
    let btc = snapshot
        .assets
        .get(&Asset::Btc)
        .ok_or("missing BTC inventory")?;
    if btc.position_lots != p.settled_lots || btc.available_lots != p.plan.available_whole_lots {
        return Err("risk snapshot differs from exact inventory observation".into());
    }
    let assessed = assess_spot(policy, snapshot, &normalize_sell_fixture(&p.intent)?, now)?;
    if assessed.limit_notional_cents != notional_cents(p)
        || assessed.required_usd_cents != 0
        || assessed.projected_position_lots != p.settled_lots - p.plan.quantity_lots
    {
        return Err("sell risk economics mismatch".into());
    }
    Ok(())
}

fn linked<'a>(
    p: &SellProposal,
    reviewer: &'a DurableReviewer,
    lease: &PortfolioLease,
) -> Result<&'a ApprovalRecord> {
    scope(reviewer, lease)?;
    let r = reviewer
        .registry()
        .active()
        .ok_or("no active sell reservation")?;
    if r.approval_id() != p.approval_id.as_str()
        || r.client_order_id() != p.intent.order().client_order_id().as_str()
        || r.fingerprint() != p.fingerprint()
        || r.request().proposal_id != p.binding_id()
        || r.request().leg_id != p.intent.identity().leg_id().as_str()
        || r.request().requested_expires_at != p.valid_until
        || r.expires_at() > p.valid_until
        || r.issued_at() < p.plan.observation_time_ms / 1000
        || r.order() != &normalize_sell_fixture(&p.intent)?
        || r.reservation().asset() != Asset::Btc
        || r.reservation().reserved_sell_lots() != p.plan.quantity_lots
        || r.reservation().reserved_usd_cents() != 0
        || r.reservation().pending_buy_lots() != 0
        || r.assessment().limit_notional_cents != notional_cents(p)
        || r.assessment().projected_position_lots != p.settled_lots - p.plan.quantity_lots
    {
        return Err("sell durable record differs from immutable proposal".into());
    }
    Ok(r)
}

/// Read-only receipt: consumption is not execution or settlement.
pub fn inspect(
    p: &SellProposal,
    reviewer: &DurableReviewer,
    lease: &PortfolioLease,
) -> Result<Value> {
    let r = linked(p, reviewer, lease)?;
    let (state, at) = match r.state() {
        ApprovalState::Reserved => ("Reserved", None),
        ApprovalState::Consumed { at } => ("Consumed", Some(at)),
        _ => return Err("sell reservation is not active".into()),
    };
    Ok(json!({
        "schema": "pauli.fixture-sell-risk-receipt.v1", "mode": "OfflineOnly",
        "portfolio_id": SELL_FIXTURE_PORTFOLIO, "binding_id": p.binding_id(),
        "intent_fingerprint": p.fingerprint(), "client_order_id": r.client_order_id(),
        "approval_id": r.approval_id(), "leg_id": r.request().leg_id,
        "risk_state": state, "issued_at": r.issued_at(), "expires_at": r.expires_at(), "consumed_at": at,
        "risk_policy_version": r.assessment().policy_version, "risk_snapshot_version": r.assessment().snapshot_version,
        "reserved_sell_lots": r.reservation().reserved_sell_lots(), "reserved_usd_cents": 0,
        "pending_buy_lots": 0, "risk_limit_notional_cents": r.assessment().limit_notional_cents,
        "projected_position_lots": r.assessment().projected_position_lots,
        "plan": p.plan(), "hold_retained": true,
        "venue_preview_verified": false, "trading_authorized": false,
        "submission_requests": 0, "ledger_postings": 0, "reservation_releases": 0,
    }))
}

pub fn reserve(
    p: &SellProposal,
    reviewer: &mut DurableReviewer,
    lease: &PortfolioLease,
    policy: &Policy,
    snapshot: &Snapshot,
    now_ms: u64,
) -> Result<Value> {
    scope(reviewer, lease)?;
    let now = p.check_clock(now_ms)?;
    p.revalidate(&p.original, &p.inventory, now_ms)?;
    economics(p, policy, snapshot, now)?;
    reviewer.reserve_sell_fixture(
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

/// Independent fresh book and inventory evidence must agree, and the riskrt
/// snapshot and policy must remain exactly equal to the reserved evidence.
pub struct FreshSellEvidence<'a> {
    pub market: &'a MarketSnapshot,
    pub inventory: &'a InventoryObservation,
    pub now_ms: u64,
}

pub fn consume(
    p: &SellProposal,
    reviewer: &mut DurableReviewer,
    lease: &PortfolioLease,
    policy: &Policy,
    snapshot: &Snapshot,
    fresh: FreshSellEvidence<'_>,
) -> Result<Value> {
    let now = p.check_clock(fresh.now_ms)?;
    let r = linked(p, reviewer, lease)?;
    if r.state() != ApprovalState::Reserved || r.is_expired(now) {
        return Err("sell approval is not reserved and unexpired".into());
    }
    if fresh.market.book.requested_at_ms / 1000 <= r.issued_at()
        || fresh.market.book.requested_at_ms <= p.plan.observation_time_ms
        || fresh.market.book.venue_time_ms <= p.original.book.venue_time_ms
        || fresh.market.book.received_at_ms <= p.original.book.received_at_ms
        || fresh.inventory.observed_at_ms / 1000 <= r.issued_at()
        || fresh.inventory.observed_at_ms <= p.inventory.observed_at_ms
    {
        return Err("new independent market and inventory observations required".into());
    }
    p.revalidate(fresh.market, fresh.inventory, fresh.now_ms)?;
    economics(p, policy, snapshot, now)?;
    reviewer.consume_sell_fixture(&p.approval_id, &p.intent, policy, snapshot, now)?;
    inspect(p, reviewer, lease)
}
