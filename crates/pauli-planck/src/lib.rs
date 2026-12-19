//! Planck paper execution foundations.
//!
//! This crate translates approved order representations into
//! Planck wire messages and supplies durable identifier mapping
//! and report recovery primitives.
//!
//! It does not open a connection, submit orders, authorize
//! trading, or automatically resend uncertain requests.

#![forbid(unsafe_code)]

use std::error::Error;
use std::fmt;
use std::io;

use pauli_core::venue::{ExecutionEnvironment, ExecutionScope, VenueId};

pub mod client_ids;
pub mod order_entry;
pub mod session;

pub use client_ids::ClientIds;
pub use order_entry::{PlanckAdapter, SymbolBinding};
pub use session::{ReportCheckpoint, ReportCursor};

#[derive(Debug)]
pub enum PlanckError {
    InvalidScope,
    InvalidState(&'static str),
    IdentityMismatch,
    ReplayGap { expected: u64, received: u64 },
    EpochChanged { expected: u64, received: u64 },
    VenueClientIdAhead { local: u64, venue: u64 },
    CorruptJournal(&'static str),
    JournalCapacity,
    JournalPoisoned,
    IdentifierExhausted,
    Io(io::Error),
    Serialization(serde_json::Error),
}

impl fmt::Display for PlanckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidScope => {
                write!(f, "expected a Planck paper or simulation scope")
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
            Self::CorruptJournal(reason) => {
                write!(f, "client ID journal corruption: {reason}")
            }
            Self::JournalCapacity => {
                write!(f, "client ID journal capacity reached")
            }
            Self::JournalPoisoned => {
                write!(f, "client ID journal requires recovery")
            }
            Self::IdentifierExhausted => {
                write!(f, "numeric identifier space exhausted")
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
            Self::Io(error) => Some(error),
            Self::Serialization(error) => Some(error),
            _ => None,
        }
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
