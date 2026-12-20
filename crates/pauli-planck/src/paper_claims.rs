//! Durable one-send claims for Planck paper execution.
//!
//! Claim persistence precedes the TCP write.
//! Neither a missing outcome nor a successful local write
//! establishes venue acceptance.
//!
//! Recovery never transmits or retries an order.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use pauli_core::lifecycle::OrderStatus;

use planck_wire::{
    NewOrder as WireOrder, VenueMessage,
};

use crate::paper_plan::{
    PlanRecord, SessionIdentity,
};
use crate::storage::JournalStorage;
use crate::{
    ApprovedPaperPlan, OrderRegistry, PlanckError,
    ReconciledBook, ReportJournal,
};

const JOURNAL_VERSION: u32 = 1;
const JOURNAL_KIND: &str = "planck-paper-claims";

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    kind: String,
    version: u32,
    identity: SessionIdentity,
}

impl Header {
    fn new(
        reports: &ReportJournal,
    ) -> Result<Self, PlanckError> {
        Ok(Self {
            kind: JOURNAL_KIND.to_owned(),
            version: JOURNAL_VERSION,
            identity:
                SessionIdentity::new(reports.checkpoint())?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaperWriteOutcome {
    /// Approval or clock failed after durable claim creation.
    /// No call to the transport write method was made.
    NotSent,

    /// The complete message was written to the local socket.
    /// This is NOT venue acceptance.
    WriteCompleted,

    /// A write error occurred. Partial or complete delivery
    /// cannot be excluded.
    Uncertain,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredClaim {
    plan: PlanRecord,
    digest: String,
    approved_ms: u64,
    claimed_ms: u64,
}

impl StoredClaim {
    fn validate(
        &self,
        registry: &OrderRegistry,
        reports: &ReportJournal,
    ) -> Result<(), PlanckError> {
        self.plan.validate_binding(registry, reports)?;

        self.plan.validate_time(self.approved_ms)?;
        self.plan.validate_time(self.claimed_ms)?;

        if self.claimed_ms < self.approved_ms {
            return Err(PlanckError::ClockFailure);
        }

        if self.digest != self.plan.digest()? {
            return Err(PlanckError::ApprovalMismatch);
        }

        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data")]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
enum JournalRecord {
    Claim(StoredClaim),

    Outcome {
        wire_client_id: u64,
        outcome: PaperWriteOutcome,
    },
}

#[derive(Debug)]
struct ClaimState {
    claim: StoredClaim,
    outcome: Option<PaperWriteOutcome>,
}

pub struct PaperClaims {
    storage: JournalStorage,
    header: Header,
    claims: BTreeMap<u64, ClaimState>,
}

impl PaperClaims {
    /// Initialize claims at the beginning of a verified
    /// paper report stream.
    ///
    /// Never use this function to replace lost historical
    /// claim evidence.
    pub fn create(
        path: &Path,
        registry: &OrderRegistry,
        reports: &ReportJournal,
    ) -> Result<Self, PlanckError> {
        registry.validate_reports(reports)?;

        if reports.checkpoint().next_report().get() != 1 {
            return Err(PlanckError::InvalidState(
                "cannot create claim journal after report history exists",
            ));
        }

        let header = Header::new(reports)?;

        let bytes = serde_json::to_vec(&header)?;

        let storage =
            JournalStorage::create(path, &bytes)?;

        Ok(Self {
            storage,
            header,
            claims: BTreeMap::new(),
        })
    }

    /// Recover durable claims and local write outcomes.
    ///
    /// Expiration is evaluated using historical claim
    /// timestamps, not the current wall clock.
    pub fn recover(
        path: &Path,
        registry: &OrderRegistry,
        reports: &ReportJournal,
    ) -> Result<Self, PlanckError> {
        registry.validate_reports(reports)?;

        let expected = Header::new(reports)?;

        let (storage, records) =
            JournalStorage::recover(path)?;

        let mut records = records.into_iter();

        let bytes = records.next().ok_or(
            PlanckError::CorruptJournal(
                "missing paper claim header",
            ),
        )?;

        let header: Header =
            serde_json::from_slice(&bytes)?;

        if header != expected {
            return Err(PlanckError::IdentityMismatch);
        }

        let mut claims =
            BTreeMap::<u64, ClaimState>::new();

        let mut last_claimed = 0_u64;
        let mut last_boundary = 1_u64;

        for bytes in records {
            let record: JournalRecord =
                serde_json::from_slice(&bytes)?;

            match record {
                JournalRecord::Claim(claim) => {
                    claim.validate(registry, reports)?;

                    let wire_id = claim.plan.wire_client_id;

                    if wire_id <= last_claimed {
                        return Err(PlanckError::CorruptJournal(
                            "nonmonotonic paper claim identifier",
                        ));
                    }

                    if claim.plan.report_boundary < last_boundary {
                        return Err(PlanckError::CorruptJournal(
                            "nonmonotonic paper claim report boundary",
                        ));
                    }

                    last_claimed = wire_id;
                    last_boundary = claim.plan.report_boundary;

                    claims.insert(
                        wire_id,
                        ClaimState {
                            claim,
                            outcome: None,
                        },
                    );
                }

                JournalRecord::Outcome {
                    wire_client_id,
                    outcome,
                } => {
                    let state = claims
                        .get_mut(&wire_client_id)
                        .ok_or(
                            PlanckError::CorruptJournal(
                                "write outcome has no claim",
                            ),
                        )?;

                    if state.outcome.is_some() {
                        return Err(PlanckError::CorruptJournal(
                            "duplicate paper write outcome",
                        ));
                    }

                    state.outcome = Some(outcome);
                }
            }
        }

        Ok(Self {
            storage,
            header,
            claims,
        })
    }

    pub fn len(&self) -> usize {
        self.claims.len()
    }

    pub fn is_empty(&self) -> bool {
        self.claims.is_empty()
    }

    pub fn is_claimed(&self, wire_client_id: u64) -> bool {
        self.claims.contains_key(&wire_client_id)
    }

    pub fn highest_claimed_id(&self) -> u64 {
        self.claims
            .last_key_value()
            .map_or(0, |(id, _)| *id)
    }

    pub fn write_outcome(
        &self,
        wire_client_id: u64,
    ) -> Option<PaperWriteOutcome> {
        self.claims
            .get(&wire_client_id)
            .and_then(|state| state.outcome)
    }

    pub fn ensure_healthy(&self) -> Result<(), PlanckError> {
        self.storage.ensure_healthy()
    }

    fn validate_context(
        &self,
        registry: &OrderRegistry,
        reports: &ReportJournal,
    ) -> Result<(), PlanckError> {
        self.ensure_healthy()?;

        registry.validate_reports(reports)?;

        if self.header != Header::new(reports)? {
            return Err(PlanckError::IdentityMismatch);
        }

        for state in self.claims.values() {
            state.claim.validate(registry, reports)?;
        }

        Ok(())
    }

    /// Confirm that every observed submission disposition
    /// has a preceding compatible durable claim.
    fn validate_report_claims(
        &self,
        reports: &ReportJournal,
    ) -> Result<(), PlanckError> {
        for report in reports.reports() {
            let wire_id = match report.message {
                VenueMessage::OrderAccepted(value) => {
                    value.client_order_id
                }
                VenueMessage::OrderRejected(value) => {
                    value.client_order_id
                }
                _ => continue,
            };

            let state = self.claims.get(&wire_id).ok_or(
                PlanckError::InvalidState(
                    "venue disposition has no durable send claim",
                ),
            )?;

            if report.sequence
                < state.claim.plan.report_boundary
            {
                return Err(PlanckError::InvalidState(
                    "venue disposition predates send claim boundary",
                ));
            }

            if state.outcome == Some(PaperWriteOutcome::NotSent) {
                return Err(PlanckError::InvalidState(
                    "venue disposition contradicts recorded no-send",
                ));
            }
        }

        Ok(())
    }

    /// Persist the one-send claim.
    ///
    /// This is crate-private: the supervised TCP session is
    /// responsible for invoking it immediately before its
    /// single transport attempt.
    pub(crate) fn claim(
        &mut self,
        registry: &OrderRegistry,
        reports: &ReportJournal,
        approved: &ApprovedPaperPlan,
        venue_high_water: u64,
        now_ms: u64,
    ) -> Result<WireOrder, PlanckError> {
        self.validate_context(registry, reports)?;

        self.validate_report_claims(reports)?;

        approved.validate_at(now_ms)?;

        approved.record.validate_binding(
            registry,
            reports,
        )?;

        if approved.record.report_boundary
            != reports.checkpoint().next_report().get()
        {
            return Err(PlanckError::InvalidState(
                "paper approval has stale report boundary",
            ));
        }

        let wire_id = approved.record.wire_client_id;

        if venue_high_water > self.highest_claimed_id() {
            return Err(PlanckError::VenueClientIdAhead {
                local: self.highest_claimed_id(),
                venue: venue_high_water,
            });
        }

        if wire_id <= self.highest_claimed_id()
            || wire_id <= venue_high_water
        {
            return Err(PlanckError::InvalidState(
                "paper client order ID already consumed or out of order",
            ));
        }

        let book = ReconciledBook::rebuild(
            registry,
            reports,
        )?;

        // Initial pilot policy: only one unresolved
        // submission is permitted per paper session.
        for client_id in self.claims.keys() {
            let prior = book.get(*client_id).ok_or(
                PlanckError::InvalidState(
                    "claim references missing reconciled order",
                ),
            )?;

            if !matches!(
                prior.status(),
                OrderStatus::Filled
                    | OrderStatus::Cancelled
                    | OrderStatus::Rejected
            ) {
                return Err(PlanckError::InvalidState(
                    "unresolved earlier paper claim blocks submission",
                ));
            }
        }

        let selected = book.get(wire_id).ok_or(
            PlanckError::InvalidState(
                "paper order is not registered",
            ),
        )?;

        if selected.status() != OrderStatus::Created {
            return Err(PlanckError::InvalidState(
                "paper order already has venue disposition",
            ));
        }

        let wire = *selected.binding().wire();

        let claim = StoredClaim {
            plan: approved.record.clone(),
            digest: approved.digest.clone(),
            approved_ms: approved.approved_ms,
            claimed_ms: now_ms,
        };

        let bytes = serde_json::to_vec(
            &JournalRecord::Claim(claim.clone()),
        )?;

        self.storage.append(&bytes)?;

        self.claims.insert(
            wire_id,
            ClaimState {
                claim,
                outcome: None,
            },
        );

        Ok(wire)
    }

    /// Persist the classified result of the local write.
    ///
    /// Existing claims remain intact even if this operation fails.
    pub(crate) fn record_outcome(
        &mut self,
        wire_client_id: u64,
        outcome: PaperWriteOutcome,
    ) -> Result<(), PlanckError> {
        self.ensure_healthy()?;

        let state = self.claims
            .get_mut(&wire_client_id)
            .ok_or(PlanckError::InvalidState(
                "write outcome has no durable claim",
            ))?;

        if state.outcome.is_some() {
            return Err(PlanckError::InvalidState(
                "paper write outcome already recorded",
            ));
        }

        let bytes = serde_json::to_vec(
            &JournalRecord::Outcome {
                wire_client_id,
                outcome,
            },
        )?;

        self.storage.append(&bytes)?;

        state.outcome = Some(outcome);

        Ok(())
    }
}
