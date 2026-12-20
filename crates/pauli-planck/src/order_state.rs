//! Economic reconciliation of one registered Planck order.
//!
//! The projection uses the existing Pauli core lifecycle.
//! Raw venue observations remain in ReportJournal.
//!
//! Registered-but-unobserved orders do not establish either
//! submission or absence of submission.

use std::collections::BTreeMap;

use pauli_core::execution::{ExecutionId, Fill};
use pauli_core::lifecycle::{OrderEvent, OrderStatus, TrackedOrder};
use pauli_core::{PriceTicks, Quantity, Side};

use planck_wire::{
    CancelReason, CancelRejected, Canceled, Executed, OrderAccepted, OrderRejected, RejectCode,
};

use crate::{OrderBinding, PlanckError};

#[derive(Debug, Clone)]
pub struct ReconciledOrder {
    binding: OrderBinding,
    tracked: TrackedOrder,
    accepted: Option<OrderAccepted>,
    rejected: Option<OrderRejected>,
    canceled: Option<Canceled>,
    executions: BTreeMap<u64, Executed>,
    cancel_rejections: u64,
    last_cancel_rejection: Option<CancelRejected>,
}

impl ReconciledOrder {
    pub(crate) fn new(binding: OrderBinding) -> Self {
        let tracked = TrackedOrder::new(binding.order().clone());

        Self {
            binding,
            tracked,
            accepted: None,
            rejected: None,
            canceled: None,
            executions: BTreeMap::new(),
            cancel_rejections: 0,
            last_cancel_rejection: None,
        }
    }

    pub fn binding(&self) -> &OrderBinding {
        &self.binding
    }

    pub fn tracked(&self) -> &TrackedOrder {
        &self.tracked
    }

    pub fn status(&self) -> OrderStatus {
        self.tracked.status()
    }

    pub fn venue_order_id(&self) -> Option<u64> {
        self.accepted.map(|report| report.order_id)
    }

    pub fn accepted(&self) -> Option<OrderAccepted> {
        self.accepted
    }

    pub fn rejected(&self) -> Option<OrderRejected> {
        self.rejected
    }

    pub fn canceled(&self) -> Option<Canceled> {
        self.canceled
    }

    pub fn filled_lots(&self) -> u64 {
        self.tracked.filled_lots()
    }

    pub fn cancelled_lots(&self) -> u64 {
        self.canceled.map_or(0, |report| u64::from(report.qty))
    }

    /// Last observed open quantity.
    ///
    /// None means venue disposition is not yet observed.
    /// It never means the order is safe to submit.
    pub fn open_lots(&self) -> Option<u64> {
        match self.status() {
            OrderStatus::Working | OrderStatus::PartiallyFilled | OrderStatus::PendingCancel => {
                Some(self.tracked.unfilled_lots())
            }

            OrderStatus::Filled | OrderStatus::Cancelled | OrderStatus::Rejected => Some(0),

            _ => None,
        }
    }

    pub fn execution_count(&self) -> usize {
        self.executions.len()
    }

    pub fn executions(&self) -> &BTreeMap<u64, Executed> {
        &self.executions
    }

    pub fn cancel_rejection_count(&self) -> u64 {
        self.cancel_rejections
    }

    pub fn last_cancel_rejection(&self) -> Option<CancelRejected> {
        self.last_cancel_rejection
    }

    pub(crate) fn accept(&mut self, report: OrderAccepted) -> Result<(), PlanckError> {
        self.check_client_id(report.client_order_id)?;

        if report.order_id == 0 {
            return Err(PlanckError::InvalidState("zero accepted venue order ID"));
        }

        if let Some(existing) = self.accepted {
            return if existing == report {
                Ok(())
            } else {
                Err(PlanckError::InvalidState("conflicting order acceptance"))
            };
        }

        if self.rejected.is_some() || self.status() != OrderStatus::Created {
            return Err(PlanckError::InvalidState(
                "acceptance conflicts with existing disposition",
            ));
        }

        let mut candidate = self.tracked.clone();

        // This is a reconstructed lifecycle transition from
        // observed acceptance, not a durable send claim.
        apply(&mut candidate, OrderEvent::SubmissionStarted)?;
        apply(&mut candidate, OrderEvent::Acknowledged)?;

        self.tracked = candidate;
        self.accepted = Some(report);

        Ok(())
    }

    pub(crate) fn reject(&mut self, report: OrderRejected) -> Result<(), PlanckError> {
        self.check_client_id(report.client_order_id)?;

        if report.reason == RejectCode::None {
            return Err(PlanckError::InvalidState(
                "order rejection has no rejection reason",
            ));
        }

        if let Some(existing) = self.rejected {
            return if existing == report {
                Ok(())
            } else {
                Err(PlanckError::InvalidState("conflicting order rejection"))
            };
        }

        if self.accepted.is_some() || self.status() != OrderStatus::Created {
            return Err(PlanckError::InvalidState(
                "rejection conflicts with existing disposition",
            ));
        }

        let mut candidate = self.tracked.clone();

        apply(&mut candidate, OrderEvent::SubmissionStarted)?;
        apply(&mut candidate, OrderEvent::Rejected)?;

        self.tracked = candidate;
        self.rejected = Some(report);

        Ok(())
    }

    pub(crate) fn execute(&mut self, report: Executed) -> Result<(), PlanckError> {
        self.check_venue_id(report.order_id)?;

        if report.match_id == 0 || report.qty == 0 || report.price <= 0 {
            return Err(PlanckError::InvalidState(
                "invalid execution quantity, price, or match ID",
            ));
        }

        if let Some(existing) = self.executions.get(&report.match_id) {
            return if *existing == report {
                Ok(())
            } else {
                Err(PlanckError::InvalidState(
                    "match ID repeated with conflicting execution data",
                ))
            };
        }

        if !matches!(
            self.status(),
            OrderStatus::Working | OrderStatus::PartiallyFilled
        ) {
            return Err(PlanckError::InvalidState(
                "new execution for non-working order",
            ));
        }

        let limit = self.binding.wire().price;

        let violates_limit = match self.binding.order().side() {
            Side::Buy => report.price > limit,
            Side::Sell => report.price < limit,
        };

        if violates_limit {
            return Err(PlanckError::InvalidState(
                "execution price violates order limit",
            ));
        }

        let quantity = u64::from(report.qty);

        let expected_leaves =
            self.tracked
                .unfilled_lots()
                .checked_sub(quantity)
                .ok_or(PlanckError::InvalidState(
                    "execution exceeds remaining quantity",
                ))?;

        if expected_leaves != u64::from(report.leaves) {
            return Err(PlanckError::InvalidState(
                "reported leaves quantity is inconsistent",
            ));
        }

        let execution_id =
            ExecutionId::new(format!("planck:{}:{}", report.order_id, report.match_id,))
                .map_err(|_| PlanckError::InvalidState("invalid normalized execution ID"))?;

        let quantity = Quantity::new(quantity)
            .map_err(|_| PlanckError::InvalidState("invalid normalized execution quantity"))?;

        let price = PriceTicks::new(report.price as u64)
            .map_err(|_| PlanckError::InvalidState("invalid normalized execution price"))?;

        let fill = Fill::new(
            self.binding.order().client_order_id().clone(),
            execution_id,
            quantity,
            price,
        );

        apply(&mut self.tracked, OrderEvent::Execution(fill))?;

        self.executions.insert(report.match_id, report);

        Ok(())
    }

    pub(crate) fn cancel(&mut self, report: Canceled) -> Result<(), PlanckError> {
        self.check_venue_id(report.order_id)?;

        if let Some(existing) = self.canceled {
            return if existing == report {
                Ok(())
            } else {
                Err(PlanckError::InvalidState(
                    "conflicting cancellation confirmation",
                ))
            };
        }

        if !matches!(
            self.status(),
            OrderStatus::Working | OrderStatus::PartiallyFilled
        ) {
            return Err(PlanckError::InvalidState(
                "cancellation for non-working order",
            ));
        }

        // Unfilled is used for IOC or market instructions.
        // This initial adapter supports Day limit orders only.
        if report.reason == CancelReason::Unfilled {
            return Err(PlanckError::InvalidState(
                "unexpected cancellation reason for Day limit order",
            ));
        }

        if report.qty == 0 || u64::from(report.qty) != self.tracked.unfilled_lots() {
            return Err(PlanckError::InvalidState(
                "cancelled quantity does not match remaining lots",
            ));
        }

        apply(&mut self.tracked, OrderEvent::CancelConfirmed)?;

        self.canceled = Some(report);

        Ok(())
    }

    pub(crate) fn cancel_rejected(&mut self, report: CancelRejected) -> Result<(), PlanckError> {
        self.check_venue_id(report.order_id)?;

        if report.reason == RejectCode::None {
            return Err(PlanckError::InvalidState(
                "cancel rejection has no rejection reason",
            ));
        }

        let count = self
            .cancel_rejections
            .checked_add(1)
            .ok_or(PlanckError::IdentifierExhausted)?;

        // No cancellation claim is tracked in this batch.
        // Preserve the observation without inventing local
        // cancellation intent or changing the economic state.
        self.cancel_rejections = count;
        self.last_cancel_rejection = Some(report);

        Ok(())
    }

    fn check_client_id(&self, client_id: u64) -> Result<(), PlanckError> {
        if client_id != self.binding.wire().client_order_id {
            return Err(PlanckError::IdentityMismatch);
        }

        Ok(())
    }

    fn check_venue_id(&self, order_id: u64) -> Result<(), PlanckError> {
        if self.venue_order_id() != Some(order_id) {
            return Err(PlanckError::IdentityMismatch);
        }

        Ok(())
    }
}

fn apply(tracked: &mut TrackedOrder, event: OrderEvent) -> Result<(), PlanckError> {
    tracked
        .apply(event)
        .map_err(|_| PlanckError::InvalidState("core order lifecycle rejected transition"))?;

    Ok(())
}
