//! Offline coordination of risk reservations and Pauli one-send claims.
//!
//! Neither this crate nor its recovery report grants live authority.

pub mod eth_binding;
pub mod ioc_binding;
pub mod market_binding;
pub mod policy_binding;
pub mod preview_authorization;
pub mod sell_binding;

use std::error::Error;
use std::path::{Path, PathBuf};

use pauli_core::ClientOrderId;

use pauli_intent::budget::{FEE_BUFFER_BPS, MAX_BUDGET_CENTS};
use pauli_intent::decimal::ExactDecimal;
use pauli_intent::preparation::ExecutionLimits;
use pauli_intent::preview_intent::PreviewIntent;

use pauli_submit::account_lock::PortfolioLease;
use pauli_submit::admission::{check_new_attempt, inspect_portfolio};
use pauli_submit::approval::ApprovedPlan;
use pauli_submit::execution::{Clock, ExecutionReceipt, execute_once};
use pauli_submit::final_checks::FinalValidator;
use pauli_submit::guard::claim_once;
use pauli_submit::inspection::AttemptState;
use pauli_submit::plan::PlanMode;
use pauli_submit::transport::{SubmissionTransport, TransportMode};

use riskrt_crypto::approval::{ApprovalRecord, ApprovalState};
use riskrt_crypto::{Policy, Snapshot};

use riskrt_pauli::durable::DurableReviewer;
use riskrt_pauli::normalize_intent;

pub struct HandoffRequest<'a> {
    pub claim_directory: &'a Path,
    pub lease: &'a PortfolioLease,
    pub approved: ApprovedPlan,
    pub preview: &'a PreviewIntent,
    pub risk_approval_id: &'a ClientOrderId,
    pub policy: &'a Policy,
    pub snapshot: &'a Snapshot,
    pub limits: &'a ExecutionLimits,
}

#[derive(Debug)]
pub struct HandoffReceipt {
    pub attempt_path: PathBuf,
    pub consumption_sequence: u64,
    pub execution: ExecutionReceipt,
}

#[derive(Debug)]
pub struct RecoveryView {
    pub risk_state: ApprovalState,
    pub attempt_state: Option<AttemptState>,
    pub pauli_portfolio_clear: bool,
}

/// Identity binding is separate from freshness validation.
///
/// This also allows historical inspection after either
/// approval has expired.
fn linked_record<'a>(
    reviewer: &'a DurableReviewer,
    lease: &PortfolioLease,
    approved: &ApprovedPlan,
    preview: &PreviewIntent,
    approval_id: &ClientOrderId,
) -> Result<&'a ApprovalRecord, Box<dyn Error>> {
    let plan = approved.plan();
    let intent = preview.intent();

    if plan.mode() != PlanMode::OfflineOnly {
        return Err("integration accepts offline plans only".into());
    }

    // Bind the entire stored preview record, not just its
    // wire payload.
    //
    // This deliberately depends on PlanDraft's serialized
    // schema.
    let encoded = serde_json::to_value(plan)?;

    if encoded.get("evidence_record") != Some(preview.record())
        || plan.payload() != &preview.record()["order_payload"]
    {
        return Err("approved plan differs from reconstructed preview".into());
    }

    let portfolio = intent.identity().portfolio_id();

    if lease.portfolio_id() != portfolio
        || reviewer.registry().portfolio_id() != portfolio
        || plan.portfolio_id() != portfolio
        || reviewer.is_poisoned()
    {
        return Err("portfolio mismatch or unhealthy risk journal".into());
    }

    let record = reviewer
        .registry()
        .get(approval_id.as_str())
        .ok_or("risk approval was not found")?;

    if record.fingerprint() != intent.fingerprint().to_string()
        || record.client_order_id() != plan.client_order_id()
        || record.request().proposal_id != intent.identity().proposal_id().as_str()
        || record.request().leg_id != intent.identity().leg_id().as_str()
        || record.order() != &normalize_intent(intent)?
    {
        return Err("risk approval belongs to a different intent".into());
    }

    Ok(record)
}

fn cents(value: u128) -> Result<ExactDecimal, Box<dyn Error>> {
    Ok(ExactDecimal::parse(&format!(
        "{}.{:02}",
        value / 100,
        value % 100
    ))?)
}

fn check_budget(record: &ApprovalRecord, preview: &PreviewIntent) -> Result<(), Box<dyn Error>> {
    let reserved = record.reservation().reserved_usd_cents();

    let notional = record.assessment().limit_notional_cents;

    let expected = notional
        .checked_mul(u128::from(10_000 + FEE_BUFFER_BPS))
        .ok_or("fee calculation overflow")?
        .div_ceil(10_000);

    if reserved == 0 || reserved > u128::from(MAX_BUDGET_CENTS) || reserved != expected {
        return Err("risk reservation is outside the pilot cash policy".into());
    }

    let estimate = &preview.record()["preview"];

    let total = ExactDecimal::parse(
        estimate["order_total"]
            .as_str()
            .ok_or("missing preview total")?,
    )?;

    let commission = ExactDecimal::parse(
        estimate["commission_total"]
            .as_str()
            .ok_or("missing preview commission")?,
    )?;

    let fee_cents = reserved
        .checked_sub(notional)
        .ok_or("invalid cash reservation")?;

    if total.compare(cents(reserved)?)?.is_gt() || commission.compare(cents(fee_cents)?)?.is_gt() {
        return Err("preview estimates exceed risk reservation".into());
    }

    Ok(())
}

/// Persist the claim, consume risk authority, then execute.
///
/// An error after claim creation does not remove the claim
/// or release any reservation.
///
/// The caller must retain both storage roots.
pub fn execute_reserved_once<T, V, C>(
    request: HandoffRequest<'_>,
    reviewer: &mut DurableReviewer,
    transport: &mut T,
    validator: &mut V,
    clock: &mut C,
) -> Result<HandoffReceipt, Box<dyn Error>>
where
    T: SubmissionTransport,
    V: FinalValidator,
    C: Clock,
{
    if transport.mode() != TransportMode::Simulator {
        return Err("this integration rejects live transport".into());
    }

    let now_ms = clock.now_ms()?;

    request.approved.validate(now_ms)?;

    let record = linked_record(
        reviewer,
        request.lease,
        &request.approved,
        request.preview,
        request.risk_approval_id,
    )?;

    let now = now_ms / 1_000;

    let deadline = record
        .expires_at()
        .checked_mul(1_000)
        .ok_or("risk expiry overflow")?;

    if record.state() != ApprovalState::Reserved
        || record.issued_at() > now
        || record.is_expired(now)
        || request.approved.plan().expires_at_ms() > deadline
        || u64::from(request.policy.fee_buffer_bps) != FEE_BUFFER_BPS
    {
        return Err("risk approval is unavailable or plan outlives risk authority".into());
    }

    check_budget(record, request.preview)?;

    check_new_attempt(request.claim_directory, request.lease, &request.approved)?;

    validator.check(&request.approved, transport.mode(), now_ms)?;

    // Claim before consumption. If the second durable write
    // fails, recovery must not issue a new permit for this
    // client ID.
    let permit = claim_once(request.claim_directory, request.approved, now_ms)?;

    let attempt_path = permit.attempt_path().to_owned();

    let consume_ms = clock.now_ms()?;

    if consume_ms < now_ms {
        return Err("clock regressed after durable claim".into());
    }

    permit.approved_plan().validate(consume_ms)?;

    let consumed = reviewer.prepare_and_consume(
        request.risk_approval_id,
        request.preview.intent(),
        request.policy,
        request.snapshot,
        request.limits,
        consume_ms / 1_000,
    )?;

    if serde_json::to_value(consumed.prepared.payload())?
        != *permit.approved_plan().plan().payload()
    {
        return Err("consumed prepared payload differs from claim".into());
    }

    // The plan deadline is no later than the risk deadline.
    // execute_once checks it again before invoking transport.
    let execution = execute_once(permit, transport, validator, clock);

    // Retain the actual classification even if outcome
    // storage failed.
    Ok(HandoffReceipt {
        attempt_path,
        consumption_sequence: consumed.sequence,
        execution,
    })
}

/// Read-only recovery while holding the same portfolio lease
/// and an opened risk journal.
///
/// No returned state grants another send or release.
pub fn inspect_handoff(
    claim_directory: &Path,
    lease: &PortfolioLease,
    approved: &ApprovedPlan,
    preview: &PreviewIntent,
    approval_id: &ClientOrderId,
    reviewer: &DurableReviewer,
) -> Result<RecoveryView, Box<dyn Error>> {
    let record = linked_record(reviewer, lease, approved, preview, approval_id)?;

    let report = inspect_portfolio(claim_directory, lease, PlanMode::OfflineOnly)?;

    let mut attempt_state = None;

    for attempt in &report.attempts {
        if attempt.client_order_id == approved.plan().client_order_id() {
            if attempt.plan_digest != approved.plan().digest() || attempt_state.is_some() {
                return Err("attempt identity differs from expected plan".into());
            }

            attempt_state = Some(attempt.state);
        }
    }

    Ok(RecoveryView {
        risk_state: record.state(),
        attempt_state,
        pauli_portfolio_clear: report.is_clear(),
    })
}
