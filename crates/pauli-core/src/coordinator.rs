//! Coordinates validation, journal synchronization and state publication.
//!
//! A proposed change is applied to a private candidate manager first.
//! Only after the journal append succeeds does that candidate become
//! visible state.
//!
//! This first implementation clones retained state for each commit.
//! It prioritizes clear commit semantics over throughput.
//!
//! No network operations or external order submissions occur here.

use std::error::Error;
use std::fmt;
use std::num::NonZeroUsize;
use std::path::Path;

use crate::journal::{JournalError, JournalWriter};
use crate::lifecycle::{ApplyOutcome, OrderEvent, TrackedOrder};
use crate::manager::{ManagerError, OrderManager};
use crate::replay::{RecordAction, ReplayRecord};
use crate::{ClientOrderId, NewOrder};

#[derive(Debug)]
pub enum CoordinatorError {
    Manager(ManagerError),
    Journal(JournalError),
    SequenceOverflow,
}

impl fmt::Display for CoordinatorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Manager(error) => error.fmt(f),
            Self::Journal(error) => error.fmt(f),
            Self::SequenceOverflow => {
                write!(f, "coordinator sequence overflow")
            }
        }
    }
}

impl Error for CoordinatorError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Manager(error) => Some(error),
            Self::Journal(error) => Some(error),
            Self::SequenceOverflow => None,
        }
    }
}

impl From<ManagerError> for CoordinatorError {
    fn from(error: ManagerError) -> Self {
        Self::Manager(error)
    }
}

impl From<JournalError> for CoordinatorError {
    fn from(error: JournalError) -> Self {
        Self::Journal(error)
    }
}

/// Single owner of committed order state and its journal.
///
/// Only new journals are supported. Existing-file recovery and append
/// require a separate locked opening procedure that is not implemented.
///
/// A poisoned journal blocks subsequent commits. In-memory state then
/// reflects the last append whose synchronization returned success,
/// while the final on-disk outcome may be uncertain.
#[derive(Debug)]
pub struct Coordinator {
    manager: OrderManager,
    journal: JournalWriter,
}

impl Coordinator {
    pub fn create(
        path: impl AsRef<Path>,
        capacity: NonZeroUsize,
    ) -> Result<Self, CoordinatorError> {
        Ok(Self {
            manager: OrderManager::new(capacity),
            journal: JournalWriter::create(path)?,
        })
    }

    pub fn last_sequence(&self) -> u64 {
        self.journal.last_sequence()
    }

    pub fn is_blocked(&self) -> bool {
        self.journal.is_poisoned()
    }

    pub fn len(&self) -> usize {
        self.manager.len()
    }

    pub fn is_empty(&self) -> bool {
        self.manager.is_empty()
    }

    pub fn get(&self, id: &ClientOrderId) -> Option<&TrackedOrder> {
        self.manager.get(id)
    }

    pub fn register(&mut self, order: NewOrder) -> Result<(), CoordinatorError> {
        self.commit(RecordAction::Register(order))?;
        Ok(())
    }

    /// Journals valid repeated events as well as state-changing events.
    ///
    /// This preserves repeated destination deliveries in the history.
    /// Execution deduplication remains a lifecycle responsibility.
    pub fn apply(
        &mut self,
        id: &ClientOrderId,
        event: OrderEvent,
    ) -> Result<ApplyOutcome, CoordinatorError> {
        self.commit(RecordAction::Event {
            client_order_id: id.clone(),
            event,
        })
    }

    fn commit(&mut self, action: RecordAction) -> Result<ApplyOutcome, CoordinatorError> {
        if self.is_blocked() {
            return Err(JournalError::WriterPoisoned.into());
        }

        let sequence = self
            .last_sequence()
            .checked_add(1)
            .ok_or(CoordinatorError::SequenceOverflow)?;

        let mut candidate = self.manager.clone();

        let outcome = match &action {
            RecordAction::Register(order) => {
                candidate.register(order.clone())?;
                ApplyOutcome::Applied
            }
            RecordAction::Event {
                client_order_id,
                event,
            } => candidate.apply(client_order_id, event.clone())?,
        };

        let record = ReplayRecord::new(sequence, action);

        // Do not publish candidate state until synchronization succeeds.
        self.journal.append(&record)?;
        self.manager = candidate;

        Ok(outcome)
    }
}
