//! Durable one-cancel claims for supervised paper execution.
//!
//! A cancelled order is not established by a local socket write.
//! Claims are retained regardless of transport disposition.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use planck_wire::{CancelOrder, CancelReason, VenueMessage};

use crate::cancel_plan::CancelRecord;
use crate::paper_plan::SessionIdentity;
use crate::storage::JournalStorage;
use crate::{
    ApprovedCancelPlan, CancelDisposition, OrderRegistry, PaperClaims, PaperWriteOutcome,
    PlanckError, ReportJournal,
};

const JOURNAL_VERSION: u32 = 1;
const JOURNAL_KIND: &str = "planck-cancel-claims";

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    kind: String,
    version: u32,
    identity: SessionIdentity,
}

impl Header {
    fn new(reports: &ReportJournal) -> Result<Self, PlanckError> {
        Ok(Self {
            kind: JOURNAL_KIND.to_owned(),
            version: JOURNAL_VERSION,
            identity: SessionIdentity::new(reports.checkpoint())?,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredCancelClaim {
    plan: CancelRecord,
    digest: String,
    approved_ms: u64,
    claimed_ms: u64,
}

impl StoredCancelClaim {
    fn validate(
        &self,
        submissions: &PaperClaims,
        registry: &OrderRegistry,
        reports: &ReportJournal,
    ) -> Result<(), PlanckError> {
        self.plan.validate_binding(submissions, registry, reports)?;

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
    Claim(Box<StoredCancelClaim>),

    Outcome {
        venue_order_id: u64,
        outcome: PaperWriteOutcome,
    },
}

#[derive(Debug)]
struct ClaimState {
    claim: StoredCancelClaim,
    outcome: Option<PaperWriteOutcome>,
}

pub struct CancelClaims {
    storage: JournalStorage,
    header: Header,
    claims: BTreeMap<u64, ClaimState>,
}

impl CancelClaims {
    pub fn create(
        path: &Path,
        submissions: &PaperClaims,
        registry: &OrderRegistry,
        reports: &ReportJournal,
    ) -> Result<Self, PlanckError> {
        submissions.validate_history(registry, reports)?;

        if reports.checkpoint().next_report().get() != 1 {
            return Err(PlanckError::InvalidState(
                "cannot initialize cancellation claims after report history exists",
            ));
        }

        let header = Header::new(reports)?;

        let bytes = serde_json::to_vec(&header)?;

        let storage = JournalStorage::create(path, &bytes)?;

        Ok(Self {
            storage,
            header,
            claims: BTreeMap::new(),
        })
    }

    pub fn recover(
        path: &Path,
        submissions: &PaperClaims,
        registry: &OrderRegistry,
        reports: &ReportJournal,
    ) -> Result<Self, PlanckError> {
        submissions.validate_history(registry, reports)?;

        let expected = Header::new(reports)?;

        let (storage, records) = JournalStorage::recover(path)?;

        let mut records = records.into_iter();

        let bytes = records.next().ok_or(PlanckError::CorruptJournal(
            "missing cancellation claim header",
        ))?;

        let header: Header = serde_json::from_slice(&bytes)?;

        if header != expected {
            return Err(PlanckError::IdentityMismatch);
        }

        let mut claims = BTreeMap::<u64, ClaimState>::new();

        let mut last_boundary = 1_u64;

        for bytes in records {
            let record: JournalRecord = serde_json::from_slice(&bytes)?;

            match record {
                JournalRecord::Claim(claim) => {
                    let claim = *claim;

                    claim.validate(submissions, registry, reports)?;

                    let venue_id = claim.plan.venue_order_id;

                    if claim.plan.report_boundary < last_boundary {
                        return Err(PlanckError::CorruptJournal(
                            "nonmonotonic cancellation claim boundary",
                        ));
                    }

                    if claims.contains_key(&venue_id) {
                        return Err(PlanckError::CorruptJournal("duplicate cancellation claim"));
                    }

                    last_boundary = claim.plan.report_boundary;

                    claims.insert(
                        venue_id,
                        ClaimState {
                            claim,
                            outcome: None,
                        },
                    );
                }

                JournalRecord::Outcome {
                    venue_order_id,
                    outcome,
                } => {
                    let state =
                        claims
                            .get_mut(&venue_order_id)
                            .ok_or(PlanckError::CorruptJournal(
                                "cancellation write outcome has no claim",
                            ))?;

                    if state.outcome.is_some() {
                        return Err(PlanckError::CorruptJournal(
                            "duplicate cancellation write outcome",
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

    pub fn is_claimed(&self, venue_order_id: u64) -> bool {
        self.claims.contains_key(&venue_order_id)
    }

    pub fn write_outcome(&self, venue_order_id: u64) -> Option<PaperWriteOutcome> {
        self.claims
            .get(&venue_order_id)
            .and_then(|state| state.outcome)
    }

    pub fn ensure_healthy(&self) -> Result<(), PlanckError> {
        self.storage.ensure_healthy()
    }

    pub(crate) fn plan(&self, venue_order_id: u64) -> Option<&CancelRecord> {
        self.claims
            .get(&venue_order_id)
            .map(|state| &state.claim.plan)
    }

    pub(crate) fn validate_context(
        &self,
        submissions: &PaperClaims,
        registry: &OrderRegistry,
        reports: &ReportJournal,
    ) -> Result<(), PlanckError> {
        self.ensure_healthy()?;

        submissions.validate_history(registry, reports)?;

        if self.header != Header::new(reports)? {
            return Err(PlanckError::IdentityMismatch);
        }

        for state in self.claims.values() {
            state.claim.validate(submissions, registry, reports)?;
        }

        Ok(())
    }

    /// Associate explicit cancellation responses with
    /// preceding durable cancellation claims.
    ///
    /// A disconnect-induced cancellation is independent
    /// terminal order evidence, not proof of a request's
    /// acceptance.
    pub(crate) fn dispositions(
        &self,
        reports: &ReportJournal,
    ) -> Result<BTreeMap<u64, CancelDisposition>, PlanckError> {
        let mut dispositions: BTreeMap<_, _> = self
            .claims
            .iter()
            .map(|(venue_id, state)| {
                let disposition = if state.outcome == Some(PaperWriteOutcome::NotSent) {
                    CancelDisposition::NotSent
                } else {
                    CancelDisposition::Unobserved
                };

                (*venue_id, disposition)
            })
            .collect();

        for report in reports.reports() {
            let (venue_id, observed) = match report.message {
                VenueMessage::Canceled(value) if value.reason == CancelReason::UserRequested => {
                    (value.order_id, CancelDisposition::Confirmed(value))
                }

                VenueMessage::CancelRejected(value) => {
                    (value.order_id, CancelDisposition::Rejected(value))
                }

                _ => continue,
            };

            let claim = self.claims.get(&venue_id).ok_or(PlanckError::InvalidState(
                "explicit cancellation response has no durable claim",
            ))?;

            if report.sequence < claim.claim.plan.report_boundary {
                return Err(PlanckError::InvalidState(
                    "cancellation response predates claim boundary",
                ));
            }

            let disposition = dispositions
                .get_mut(&venue_id)
                .ok_or(PlanckError::IdentityMismatch)?;

            match *disposition {
                CancelDisposition::Unobserved => {
                    *disposition = observed;
                }

                CancelDisposition::NotSent => {
                    return Err(PlanckError::InvalidState(
                        "cancellation response contradicts local no-send",
                    ));
                }

                existing if existing == observed => {
                    // Exact duplicate observation.
                }

                _ => {
                    return Err(PlanckError::InvalidState(
                        "conflicting cancellation responses",
                    ));
                }
            }
        }

        Ok(dispositions)
    }

    pub(crate) fn claim(
        &mut self,
        submissions: &PaperClaims,
        registry: &OrderRegistry,
        reports: &ReportJournal,
        approved: &ApprovedCancelPlan,
        now_ms: u64,
    ) -> Result<CancelOrder, PlanckError> {
        self.validate_context(submissions, registry, reports)?;

        self.dispositions(reports)?;

        approved.validate_at(now_ms)?;

        if approved.record.report_boundary != reports.checkpoint().next_report().get() {
            return Err(PlanckError::InvalidState(
                "cancellation approval has stale report boundary",
            ));
        }

        approved
            .record
            .validate_binding(submissions, registry, reports)?;

        let venue_order_id = approved.record.venue_order_id;

        if self.claims.contains_key(&venue_order_id) {
            return Err(PlanckError::InvalidState(
                "venue order already has a cancellation claim",
            ));
        }

        let claim = StoredCancelClaim {
            plan: approved.record.clone(),
            digest: approved.digest.clone(),
            approved_ms: approved.approved_ms,
            claimed_ms: now_ms,
        };

        let bytes = serde_json::to_vec(&JournalRecord::Claim(Box::new(claim.clone())))?;

        self.storage.append(&bytes)?;

        self.claims.insert(
            venue_order_id,
            ClaimState {
                claim,
                outcome: None,
            },
        );

        Ok(CancelOrder {
            order_id: venue_order_id,
        })
    }

    pub(crate) fn record_outcome(
        &mut self,
        venue_order_id: u64,
        outcome: PaperWriteOutcome,
    ) -> Result<(), PlanckError> {
        self.ensure_healthy()?;

        let state = self
            .claims
            .get_mut(&venue_order_id)
            .ok_or(PlanckError::InvalidState(
                "cancellation outcome has no durable claim",
            ))?;

        if state.outcome.is_some() {
            return Err(PlanckError::InvalidState(
                "cancellation write outcome already recorded",
            ));
        }

        let bytes = serde_json::to_vec(&JournalRecord::Outcome {
            venue_order_id,
            outcome,
        })?;

        self.storage.append(&bytes)?;

        state.outcome = Some(outcome);

        Ok(())
    }
}
