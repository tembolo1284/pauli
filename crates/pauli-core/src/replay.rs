//! Deterministic reconstruction from ordered in-memory records.
//!
//! Records must begin at sequence 1 and be contiguous.
//! This is a replay model, not a durable journal or file format.

use std::error::Error;
use std::fmt;
use std::num::NonZeroUsize;

use crate::lifecycle::OrderEvent;
use crate::manager::{ManagerError, OrderManager};
use crate::{ClientOrderId, NewOrder};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordAction {
    Register(NewOrder),
    Event {
        client_order_id: ClientOrderId,
        event: OrderEvent,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayRecord {
    sequence: u64,
    action: RecordAction,
}

impl ReplayRecord {
    pub fn new(sequence: u64, action: RecordAction) -> Self {
        Self { sequence, action }
    }

    pub fn sequence(&self) -> u64 {
        self.sequence
    }

    pub fn action(&self) -> &RecordAction {
        &self.action
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplayError {
    UnexpectedSequence { expected: u64, received: u64 },
    SequenceOverflow,
    Apply { sequence: u64, source: ManagerError },
}

impl fmt::Display for ReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedSequence { expected, received } => {
                write!(
                    f,
                    "expected record sequence {expected}, received {received}"
                )
            }
            Self::SequenceOverflow => {
                write!(f, "record sequence overflow")
            }
            Self::Apply { sequence, source } => {
                write!(f, "record {sequence} failed: {source}")
            }
        }
    }
}

impl Error for ReplayError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Apply { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// Builds fresh state and returns it only if every record succeeds.
///
/// The caller's existing manager is never mutated. Replay errors must
/// be investigated rather than bypassed by skipping records.
pub fn replay(
    capacity: NonZeroUsize,
    records: &[ReplayRecord],
) -> Result<OrderManager, ReplayError> {
    let mut manager = OrderManager::new(capacity);
    let mut previous = 0_u64;

    for record in records {
        let expected = previous
            .checked_add(1)
            .ok_or(ReplayError::SequenceOverflow)?;

        if record.sequence != expected {
            return Err(ReplayError::UnexpectedSequence {
                expected,
                received: record.sequence,
            });
        }

        let result = match &record.action {
            RecordAction::Register(order) => manager.register(order.clone()),
            RecordAction::Event {
                client_order_id,
                event,
            } => manager.apply(client_order_id, event.clone()).map(|_| ()),
        };

        result.map_err(|source| ReplayError::Apply {
            sequence: record.sequence,
            source,
        })?;

        previous = record.sequence;
    }

    Ok(manager)
}
