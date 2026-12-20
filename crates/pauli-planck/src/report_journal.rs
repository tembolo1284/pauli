//! Durable Planck execution report journal.
//!
//! Recovery derives the next report sequence from the journal.
//! The report and its cursor transition are one logical record.
//!
//! This journal preserves venue observations. It does not yet
//! perform economic reconciliation or authorize submission.

use std::num::NonZeroU64;
use std::path::Path;

use serde::{Deserialize, Serialize};

use pauli_core::venue::ExecutionEnvironment;
use planck_wire::VenueMessage;

use crate::framing::{decode_report, encode_report};
use crate::storage::JournalStorage;
use crate::{ClientIds, PlanckError, ReportCheckpoint};

const FORMAT_VERSION: u32 = 1;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    version: u32,
    environment: String,
    instance_id: String,
    account_id: String,
    portfolio_id: String,
    client_id: u16,
    epoch: u64,
}

impl Header {
    fn new(ids: &ClientIds, checkpoint: &ReportCheckpoint) -> Result<Self, PlanckError> {
        if checkpoint.scope() != ids.scope() || checkpoint.client_id() != ids.client_id() {
            return Err(PlanckError::IdentityMismatch);
        }

        ids.check_venue_high_water(0)?;

        let scope = ids.scope();

        let environment = match scope.environment() {
            ExecutionEnvironment::Paper => "paper",
            ExecutionEnvironment::OfflineSimulation => "simulation",
            _ => return Err(PlanckError::InvalidScope),
        };

        Ok(Self {
            version: FORMAT_VERSION,
            environment: environment.to_owned(),
            instance_id: scope.instance_id().to_string(),
            account_id: scope.account_id().to_string(),
            portfolio_id: scope.portfolio_id().to_string(),
            client_id: ids.client_id().get(),
            epoch: checkpoint.epoch().get(),
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredReport {
    sequence: u64,
    wire_bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordedReport {
    pub sequence: u64,
    pub message: VenueMessage,
}

pub struct ReportJournal {
    storage: JournalStorage,
    checkpoint: ReportCheckpoint,
    reports: Vec<RecordedReport>,
}

impl ReportJournal {
    /// Create a journal for a new, verified report stream.
    ///
    /// The initial sequence must be one. Historical gaps
    /// must not be bypassed by creating a new journal.
    pub fn create(
        path: &Path,
        ids: &ClientIds,
        initial: &ReportCheckpoint,
    ) -> Result<Self, PlanckError> {
        if initial.next_report().get() != 1 {
            return Err(PlanckError::InvalidState(
                "new report journal must begin at sequence one",
            ));
        }

        let header = Header::new(ids, initial)?;

        let bytes = serde_json::to_vec(&header)?;

        let storage = JournalStorage::create(path, &bytes)?;

        Ok(Self {
            storage,
            checkpoint: initial.clone(),
            reports: Vec::new(),
        })
    }

    /// Recover an existing journal.
    ///
    /// No records are repaired, truncated, or rewritten.
    /// No venue requests are performed.
    pub fn recover(path: &Path, ids: &ClientIds) -> Result<Self, PlanckError> {
        let (storage, records) = JournalStorage::recover(path)?;

        let mut records = records.into_iter();

        let header_bytes = records
            .next()
            .ok_or(PlanckError::CorruptJournal("missing report header"))?;

        let header: Header = serde_json::from_slice(&header_bytes)?;

        let epoch = NonZeroU64::new(header.epoch)
            .ok_or(PlanckError::CorruptJournal("zero report epoch"))?;

        let initial =
            ReportCheckpoint::new(ids.scope().clone(), ids.client_id(), epoch, NonZeroU64::MIN)?;

        let expected = Header::new(ids, &initial)?;

        if header != expected {
            return Err(PlanckError::IdentityMismatch);
        }

        let mut checkpoint = initial;
        let mut reports = Vec::new();

        for bytes in records {
            let stored: StoredReport = serde_json::from_slice(&bytes)?;

            let expected_sequence = checkpoint.next_report().get();

            if stored.sequence != expected_sequence {
                return Err(PlanckError::ReplayGap {
                    expected: expected_sequence,
                    received: stored.sequence,
                });
            }

            let message = decode_report(&stored.wire_bytes)?;

            reports.push(RecordedReport {
                sequence: stored.sequence,
                message,
            });

            checkpoint = advance(&checkpoint)?;
        }

        Ok(Self {
            storage,
            checkpoint,
            reports,
        })
    }

    pub fn checkpoint(&self) -> &ReportCheckpoint {
        &self.checkpoint
    }

    pub fn reports(&self) -> &[RecordedReport] {
        &self.reports
    }

    pub fn ensure_healthy(&self) -> Result<(), PlanckError> {
        self.storage.ensure_healthy()
    }

    /// Persist one numbered report and its cursor transition.
    ///
    /// Intended to be called by ReportCursor::observe.
    ///
    /// In-memory state is advanced only after synchronization.
    pub fn append(
        &mut self,
        current: &ReportCheckpoint,
        message: &VenueMessage,
        candidate: &ReportCheckpoint,
    ) -> Result<(), PlanckError> {
        self.ensure_healthy()?;

        if current != &self.checkpoint {
            return Err(PlanckError::IdentityMismatch);
        }

        let expected = advance(current)?;

        if candidate != &expected {
            return Err(PlanckError::InvalidState(
                "invalid report checkpoint transition",
            ));
        }

        let wire_bytes = encode_report(message)?;

        // Check that the persisted representation is also
        // independently decodable by the authoritative codec.
        if decode_report(&wire_bytes)? != *message {
            return Err(PlanckError::InvalidState("report does not round trip"));
        }

        let sequence = current.next_report().get();

        let record = StoredReport {
            sequence,
            wire_bytes,
        };

        let payload = serde_json::to_vec(&record)?;

        self.storage.append(&payload)?;

        self.reports.push(RecordedReport {
            sequence,
            message: *message,
        });

        self.checkpoint = expected;

        Ok(())
    }
}

fn advance(current: &ReportCheckpoint) -> Result<ReportCheckpoint, PlanckError> {
    let next = current
        .next_report()
        .get()
        .checked_add(1)
        .and_then(NonZeroU64::new)
        .ok_or(PlanckError::IdentifierExhausted)?;

    ReportCheckpoint::new(
        current.scope().clone(),
        current.client_id(),
        current.epoch(),
        next,
    )
}
