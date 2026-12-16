//! Coordinates validation, journal synchronization and state publication.
//!
//! Existing journals are locked and replayed before commits are accepted.
//! Proposed changes are validated against a private candidate manager.
//! Candidate state becomes visible only after journal synchronization.
//!
//! No external order submissions occur here.

use std::error::Error;
use std::fmt;
use std::num::NonZeroUsize;
use std::path::Path;

use crate::journal::{JournalError, JournalWriter};
use crate::lifecycle::{ApplyOutcome, OrderEvent, TrackedOrder};
use crate::manager::{ManagerError, OrderManager};
use crate::replay::{RecordAction, ReplayError, ReplayRecord, replay};
use crate::{ClientOrderId, NewOrder};

#[derive(Debug)]
pub enum CoordinatorError {
    Manager(ManagerError),
    Journal(JournalError),
    Replay(ReplayError),
    SequenceOverflow,
}

impl fmt::Display for CoordinatorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Manager(error) => error.fmt(f),
            Self::Journal(error) => error.fmt(f),
            Self::Replay(error) => error.fmt(f),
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
            Self::Replay(error) => Some(error),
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

impl From<ReplayError> for CoordinatorError {
    fn from(error: ReplayError) -> Self {
        Self::Replay(error)
    }
}

/// Owns committed order state and an exclusively locked journal.
///
/// Reopening reconstructs local state only. Destination reconciliation
/// is still required before external trading can resume.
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

    /// Retains the exclusive journal lock throughout replay.
    ///
    /// A framing, sequence, lifecycle or capacity error rejects opening.
    /// The journal is not repaired or truncated.
    pub fn open_existing(
        path: impl AsRef<Path>,
        capacity: NonZeroUsize,
        max_records: usize,
    ) -> Result<Self, CoordinatorError> {
        let (journal, records) = JournalWriter::open_existing(path, max_records)?;

        let manager = replay(capacity, &records)?;

        Ok(Self { manager, journal })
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

    /// Valid repeated destination events are retained in the journal.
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

        self.journal.append(&record)?;
        self.manager = candidate;

        Ok(outcome)
    }
}
