//! In-memory lifecycle tracking for one order.
//!
//! This module performs no I/O and provides no durability.
//!
//! SubmissionStarted must eventually be journaled before external
//! submission. An unresolved submission must be reconciled rather than
//! blindly retried.
//!
//! A cancellation confirmation closes the unfilled remainder. It does
//! not prevent an earlier execution from arriving late.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;

use crate::NewOrder;
use crate::execution::{ExecutionId, Fill};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderStatus {
    Created,
    PendingSubmit,
    SubmissionUnknown,
    Working,
    PartiallyFilled,
    PendingCancel,
    Cancelled,
    Filled,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrderEvent {
    SubmissionStarted,
    SubmissionUncertain,
    Acknowledged,
    CancelRequested,
    CancelRejected,
    CancelConfirmed,
    Rejected,
    Execution(Fill),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyOutcome {
    Applied,
    Duplicate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LifecycleError {
    InvalidTransition {
        status: OrderStatus,
        event: &'static str,
    },
    WrongOrder,
    ConflictingExecution {
        execution_id: ExecutionId,
    },
    Overfill {
        remaining: u64,
        received: u64,
    },
}

impl fmt::Display for LifecycleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTransition { status, event } => {
                write!(f, "cannot apply {event} while order is {status:?}")
            }
            Self::WrongOrder => {
                write!(f, "execution belongs to a different order")
            }
            Self::ConflictingExecution { execution_id } => {
                write!(
                    f,
                    "execution {execution_id} was repeated with different data"
                )
            }
            Self::Overfill {
                remaining,
                received,
            } => {
                write!(
                    f,
                    "execution quantity {received} exceeds remaining quantity {remaining}"
                )
            }
        }
    }
}

impl Error for LifecycleError {}

#[derive(Debug, Clone)]
pub struct TrackedOrder {
    order: NewOrder,
    status: OrderStatus,
    filled_lots: u64,
    executions: BTreeMap<ExecutionId, Fill>,
}

impl TrackedOrder {
    pub fn new(order: NewOrder) -> Self {
        Self {
            order,
            status: OrderStatus::Created,
            filled_lots: 0,
            executions: BTreeMap::new(),
        }
    }

    pub fn order(&self) -> &NewOrder {
        &self.order
    }

    pub fn status(&self) -> OrderStatus {
        self.status
    }

    pub fn filled_lots(&self) -> u64 {
        self.filled_lots
    }

    /// Quantity not accounted for by executions.
    ///
    /// For cancelled or rejected orders, this is not working quantity.
    pub fn unfilled_lots(&self) -> u64 {
        self.order.quantity().lots() - self.filled_lots
    }

    pub fn execution_count(&self) -> usize {
        self.executions.len()
    }

    /// Applies an event atomically to this in-memory object.
    ///
    /// An error leaves the object unchanged.
    pub fn apply(&mut self, event: OrderEvent) -> Result<ApplyOutcome, LifecycleError> {
        use OrderStatus::*;

        let next = match event {
            OrderEvent::SubmissionStarted => {
                if self.status != Created {
                    return Err(self.invalid("submission_started"));
                }
                PendingSubmit
            }

            OrderEvent::SubmissionUncertain => match self.status {
                PendingSubmit => SubmissionUnknown,
                SubmissionUnknown => return Ok(ApplyOutcome::Duplicate),
                _ => return Err(self.invalid("submission_uncertain")),
            },

            OrderEvent::Acknowledged => match self.status {
                PendingSubmit | SubmissionUnknown => Working,
                Working | PartiallyFilled | PendingCancel | Cancelled | Filled => {
                    return Ok(ApplyOutcome::Duplicate);
                }
                _ => return Err(self.invalid("acknowledged")),
            },

            OrderEvent::CancelRequested => match self.status {
                Working | PartiallyFilled => PendingCancel,
                PendingCancel => return Ok(ApplyOutcome::Duplicate),
                _ => return Err(self.invalid("cancel_requested")),
            },

            OrderEvent::CancelRejected => {
                if self.status != PendingCancel {
                    return Err(self.invalid("cancel_rejected"));
                }

                if self.filled_lots == 0 {
                    Working
                } else {
                    PartiallyFilled
                }
            }

            // Also accepts destination-initiated cancellations, such
            // as expiry, without requiring a local cancel request.
            OrderEvent::CancelConfirmed => match self.status {
                PendingSubmit | SubmissionUnknown | Working | PartiallyFilled | PendingCancel => {
                    Cancelled
                }
                Cancelled | Filled => return Ok(ApplyOutcome::Duplicate),
                _ => return Err(self.invalid("cancel_confirmed")),
            },

            OrderEvent::Rejected => match self.status {
                PendingSubmit | SubmissionUnknown => Rejected,
                Rejected => return Ok(ApplyOutcome::Duplicate),
                _ => return Err(self.invalid("rejected")),
            },

            OrderEvent::Execution(fill) => return self.apply_fill(fill),
        };

        self.status = next;
        Ok(ApplyOutcome::Applied)
    }

    fn apply_fill(&mut self, fill: Fill) -> Result<ApplyOutcome, LifecycleError> {
        use OrderStatus::*;

        if fill.client_order_id() != self.order.client_order_id() {
            return Err(LifecycleError::WrongOrder);
        }

        if let Some(existing) = self.executions.get(fill.execution_id()) {
            return if existing == &fill {
                Ok(ApplyOutcome::Duplicate)
            } else {
                Err(LifecycleError::ConflictingExecution {
                    execution_id: fill.execution_id().clone(),
                })
            };
        }

        if matches!(self.status, Created | Rejected | Filled) {
            return Err(self.invalid("execution"));
        }

        let received = fill.quantity().lots();
        let remaining = self.unfilled_lots();

        if received > remaining {
            return Err(LifecycleError::Overfill {
                remaining,
                received,
            });
        }

        // Checking against remaining quantity also prevents overflow.
        let total = self.filled_lots + received;

        let next = if total == self.order.quantity().lots() {
            Filled
        } else if self.status == Cancelled {
            Cancelled
        } else if self.status == PendingCancel {
            PendingCancel
        } else {
            PartiallyFilled
        };

        self.executions.insert(fill.execution_id().clone(), fill);
        self.filled_lots = total;
        self.status = next;

        Ok(ApplyOutcome::Applied)
    }

    fn invalid(&self, event: &'static str) -> LifecycleError {
        LifecycleError::InvalidTransition {
            status: self.status,
            event,
        }
    }
}
