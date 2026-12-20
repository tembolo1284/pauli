//! Read-only inspection of cancellation evidence.
//!
//! Cancellation disposition and economic order state
//! are separate concepts.

use pauli_core::lifecycle::OrderStatus;
use planck_wire::{CancelRejected, Canceled};

use crate::{
    CancelClaims, OrderRegistry, PaperClaims, PaperWriteOutcome, PlanckError, ReconciledBook,
    ReportCheckpoint, ReportJournal,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelDisposition {
    /// No explicit cancellation response has been observed.
    Unobserved,

    /// A durable claim exists but the write was not invoked.
    NotSent,

    /// The venue confirmed removal by user-requested cancellation.
    Confirmed(Canceled),

    /// The venue refused the cancellation request.
    Rejected(CancelRejected),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CancelInspection {
    pub wire_client_id: u64,
    pub venue_order_id: u64,
    pub observed_open_at_approval: u64,

    pub local_write_outcome: Option<PaperWriteOutcome>,
    pub disposition: CancelDisposition,

    pub order_status: OrderStatus,
    pub filled_lots: u64,
    pub cancelled_lots: u64,
    pub open_lots: Option<u64>,

    pub checkpoint: ReportCheckpoint,
}

impl CancelInspection {
    pub fn order_is_terminal(&self) -> bool {
        matches!(
            self.order_status,
            OrderStatus::Filled | OrderStatus::Cancelled | OrderStatus::Rejected
        )
    }

    pub fn cancellation_confirmed(&self) -> bool {
        matches!(self.disposition, CancelDisposition::Confirmed(_))
    }
}

/// Inspect an existing cancellation claim.
///
/// No network requests are made and no journals are modified.
pub fn inspect_cancel(
    cancels: &CancelClaims,
    submissions: &PaperClaims,
    registry: &OrderRegistry,
    reports: &ReportJournal,
    venue_order_id: u64,
) -> Result<CancelInspection, PlanckError> {
    cancels.validate_context(submissions, registry, reports)?;

    let plan = cancels
        .plan(venue_order_id)
        .ok_or(PlanckError::InvalidState(
            "no durable cancellation claim for venue order",
        ))?;

    let dispositions = cancels.dispositions(reports)?;

    let disposition = *dispositions
        .get(&venue_order_id)
        .ok_or(PlanckError::IdentityMismatch)?;

    let book = ReconciledBook::rebuild(registry, reports)?;

    let order = book
        .get(plan.wire_client_id)
        .ok_or(PlanckError::InvalidState(
            "cancellation order unavailable in reconciliation",
        ))?;

    if order.venue_order_id() != Some(venue_order_id) {
        return Err(PlanckError::IdentityMismatch);
    }

    Ok(CancelInspection {
        wire_client_id: plan.wire_client_id,
        venue_order_id,
        observed_open_at_approval: plan.observed_open_lots,

        local_write_outcome: cancels.write_outcome(venue_order_id),

        disposition,

        order_status: order.status(),
        filled_lots: order.filled_lots(),
        cancelled_lots: order.cancelled_lots(),
        open_lots: order.open_lots(),

        checkpoint: book.checkpoint().clone(),
    })
}
