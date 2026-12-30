//! Planck paper execution adapter.
//!
//! Provides exact wire translation, durable identifier mapping,
//! session recovery, order registration, report persistence,
//! economic reconciliation, and supervised paper submission
//! and cancellation.

#![forbid(unsafe_code)]

use std::error::Error;
use std::fmt;
use std::io;

use pauli_core::venue::{ExecutionEnvironment, ExecutionScope, VenueId};

pub mod binding;
pub mod cancel_claims;
pub mod cancel_inspection;
pub mod cancel_plan;
pub mod client_ids;
pub mod continuation;
pub mod framing;
pub mod order_entry;
pub mod order_state;
pub mod paper_claims;
pub mod paper_plan;
pub mod reconciliation;
pub mod registration;
pub mod report_journal;
pub mod session;
pub mod tcp;

mod storage;

pub use binding::OrderBinding;
pub use cancel_claims::CancelClaims;
pub use cancel_inspection::{CancelDisposition, CancelInspection, inspect_cancel};
pub use cancel_plan::{ApprovedCancelPlan, CancelPlan};
pub use client_ids::ClientIds;
pub use order_entry::{PlanckAdapter, SymbolBinding};
pub use order_state::ReconciledOrder;
pub use paper_claims::{PaperClaims, PaperWriteOutcome};
pub use paper_plan::{ApprovedPaperPlan, PaperPlan};
pub use reconciliation::ReconciledBook;
pub use registration::OrderRegistry;
pub use report_journal::{RecordedReport, ReportJournal};
pub use session::{ReportCheckpoint, ReportCursor};
pub use tcp::{ObservedMessage, PaperCancelResult, PaperSubmissionResult, TcpSession};

#[derive(Debug)]
pub enum PlanckError {
    InvalidScope,
    InvalidState(&'static str),
    IdentityMismatch,
    ReplayGap {
        expected: u64,
        received: u64,
    },
    EpochChanged {
        expected: u64,
        received: u64,
    },
    VenueClientIdAhead {
        local: u64,
        venue: u64,
    },
    ReportConflict {
        sequence: u64,
        cause: Box<PlanckError>,
    },
    CorruptJournal(&'static str),
    JournalCapacity,
    JournalPoisoned,
    IdentifierExhausted,
    ApprovalExpired,
    ApprovalMismatch,
    ClockFailure,
    LoginRefused(planck_wire::LoginRejectReason),
    VenueRefused(planck_wire::Verdict),
    Wire(planck_wire::WireError),
    Io(io::Error),
    Serialization(serde_json::Error),
}

impl fmt::Display for PlanckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidScope => {
                write!(f, "invalid Planck execution scope")
            }
            Self::InvalidState(reason) => {
                write!(f, "invalid Planck state: {reason}")
            }
            Self::IdentityMismatch => {
                write!(f, "Planck execution identity mismatch")
            }
            Self::ReplayGap { expected, received } => {
                write!(
                    f,
                    "report replay mismatch: expected {expected}, received {received}"
                )
            }
            Self::EpochChanged { expected, received } => {
                write!(
                    f,
                    "venue epoch changed: expected {expected}, received {received}"
                )
            }
            Self::VenueClientIdAhead { local, venue } => {
                write!(
                    f,
                    "venue client ID high-water mark {venue} exceeds local {local}"
                )
            }
            Self::ReportConflict { sequence, cause } => {
                write!(f, "reconciliation failed at report {sequence}: {cause}")
            }
            Self::CorruptJournal(reason) => {
                write!(f, "journal corruption: {reason}")
            }
            Self::JournalCapacity => {
                write!(f, "journal capacity reached")
            }
            Self::JournalPoisoned => {
                write!(f, "journal requires recovery")
            }
            Self::IdentifierExhausted => {
                write!(f, "numeric identifier space exhausted")
            }
            Self::ApprovalExpired => {
                write!(f, "paper approval has expired")
            }
            Self::ApprovalMismatch => {
                write!(f, "paper approval does not match exact plan")
            }
            Self::ClockFailure => {
                write!(f, "invalid system clock")
            }
            Self::VenueRefused(reason) => write!(f, "Planck venue refused: {}", reason.name()),
            Self::LoginRefused(reason) => {
                write!(f, "Planck login refused: {reason:?}")
            }
            Self::Wire(error) => {
                write!(f, "Planck wire failure: {error}")
            }
            Self::Io(error) => write!(f, "I/O failure: {error}"),
            Self::Serialization(error) => {
                write!(f, "serialization failure: {error}")
            }
        }
    }
}

impl Error for PlanckError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::ReportConflict { cause, .. } => Some(cause.as_ref()),
            Self::Wire(error) => Some(error),
            Self::Io(error) => Some(error),
            Self::Serialization(error) => Some(error),
            _ => None,
        }
    }
}

impl From<planck_wire::WireError> for PlanckError {
    fn from(error: planck_wire::WireError) -> Self {
        Self::Wire(error)
    }
}

impl From<io::Error> for PlanckError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for PlanckError {
    fn from(error: serde_json::Error) -> Self {
        Self::Serialization(error)
    }
}

pub(crate) fn validate_scope(scope: &ExecutionScope) -> Result<(), PlanckError> {
    if !matches!(scope.venue(), VenueId::Planck) {
        return Err(PlanckError::InvalidScope);
    }

    if !matches!(
        scope.environment(),
        ExecutionEnvironment::Paper | ExecutionEnvironment::OfflineSimulation
    ) {
        return Err(PlanckError::InvalidScope);
    }

    Ok(())
}
