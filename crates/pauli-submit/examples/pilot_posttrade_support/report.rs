//! Stable JSON diagnostics alongside,
//! never in place of, canonical records.

use serde_json::{Value, json};

use pauli_submit::monitor::AcceptedClaim;
use pauli_submit::settlement::SettlementAudit;

use super::cash::{self, CashStatus};
use super::context::Context;

pub fn envelope(
    context: &Context,
    action: &str,
    details: Value,
) -> Value {
    json!({
        "version": 1,
        "action": action,
        "mode": context.inspection.mode,
        "client_order_id": context.inspection.client_order_id,
        "plan_digest": context.inspection.plan_digest,
        "attempt_state": context.inspection.state,
        "approved_budget_cents": context.cash_budget_cents(),

        "submission_requests": 0,
        "cancellation_requests": 0,
        "trading_authorized": false,

        "details": details
    })
}

pub fn settlement(
    context: &Context,
    claim: &AcceptedClaim,
    audit: &SettlementAudit,
    completion_verified: bool,
) -> Result<(Value, bool), &'static str> {
    let cash = cash::assess(
        &audit.recovered_value,
        &audit.recovered_commission,
        context.cash_budget_cents(),
        audit.terminal_ready,
    )?;

    let clean = audit.terminal_ready
        && cash.status != CashStatus::AboveCap
        && (
            context.inspection.mode
                == pauli_submit::plan::PlanMode::OfflineOnly
                || cash.status == CashStatus::WithinCap
        );

    Ok((
        json!({
            "venue_order_id": claim.venue_order_id(),
            "product_id": claim.product_id(),

            "audit": audit,
            "cash": cash,

            "completion_verified": completion_verified,
            "wallet_reconciled": false,
            "operator_review_required": !clean
        }),
        clean,
    ))
}
