//! Expiring authorization for one supervised Planck cancellation.

use std::num::NonZeroU64;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use pauli_core::lifecycle::OrderStatus;

use crate::paper_plan::{MAX_PLAN_LIFETIME_MS, SessionIdentity, unix_millis};
use crate::{OrderRegistry, PaperClaims, PlanckError, ReconciledBook, ReportJournal};

const CANCEL_PLAN_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CancelRecord {
    pub(crate) version: u32,
    pub(crate) identity: SessionIdentity,
    pub(crate) wire_client_id: u64,
    pub(crate) venue_order_id: u64,
    pub(crate) observed_open_lots: u64,
    pub(crate) submission_digest: String,
    pub(crate) report_boundary: u64,
    pub(crate) created_ms: u64,
    pub(crate) expires_ms: u64,
}

impl CancelRecord {
    pub(crate) fn digest(&self) -> Result<String, PlanckError> {
        let mut hasher = Sha256::new();

        hasher.update(b"pauli-planck-cancel-plan-v1\n");
        hasher.update(serde_json::to_vec(self)?);

        Ok(format!("{:x}", hasher.finalize()))
    }

    pub(crate) fn validate_time(&self, now_ms: u64) -> Result<(), PlanckError> {
        if self.version != CANCEL_PLAN_VERSION {
            return Err(PlanckError::ApprovalMismatch);
        }

        let lifetime = self
            .expires_ms
            .checked_sub(self.created_ms)
            .ok_or(PlanckError::ApprovalMismatch)?;

        if lifetime == 0 || lifetime > MAX_PLAN_LIFETIME_MS {
            return Err(PlanckError::ApprovalMismatch);
        }

        if now_ms < self.created_ms {
            return Err(PlanckError::ClockFailure);
        }

        if now_ms >= self.expires_ms {
            return Err(PlanckError::ApprovalExpired);
        }

        Ok(())
    }

    pub(crate) fn validate_binding(
        &self,
        submissions: &PaperClaims,
        registry: &OrderRegistry,
        reports: &ReportJournal,
    ) -> Result<(), PlanckError> {
        if self.identity != SessionIdentity::new(reports.checkpoint())? {
            return Err(PlanckError::IdentityMismatch);
        }

        if submissions.claim_digest(self.wire_client_id) != Some(self.submission_digest.as_str()) {
            return Err(PlanckError::ApprovalMismatch);
        }

        let boundary = NonZeroU64::new(self.report_boundary).ok_or(PlanckError::InvalidState(
            "zero cancellation report boundary",
        ))?;

        let book = ReconciledBook::rebuild_at(registry, reports, boundary)?;

        let order = book
            .get(self.wire_client_id)
            .ok_or(PlanckError::InvalidState(
                "cancellation order is not registered",
            ))?;

        if !matches!(
            order.status(),
            OrderStatus::Working | OrderStatus::PartiallyFilled
        ) {
            return Err(PlanckError::InvalidState(
                "cancellation requires an observed working order",
            ));
        }

        if order.venue_order_id() != Some(self.venue_order_id) {
            return Err(PlanckError::IdentityMismatch);
        }

        if self.observed_open_lots == 0 || order.open_lots() != Some(self.observed_open_lots) {
            return Err(PlanckError::ApprovalMismatch);
        }

        Ok(())
    }
}

#[derive(Debug)]
pub struct CancelPlan {
    record: CancelRecord,
    digest: String,
}

impl CancelPlan {
    pub fn prepare(
        submissions: &PaperClaims,
        registry: &OrderRegistry,
        reports: &ReportJournal,
        wire_client_id: u64,
        lifetime_ms: u64,
    ) -> Result<Self, PlanckError> {
        if lifetime_ms == 0 || lifetime_ms > MAX_PLAN_LIFETIME_MS {
            return Err(PlanckError::InvalidState(
                "invalid cancellation plan lifetime",
            ));
        }

        submissions.validate_history(registry, reports)?;

        let identity = SessionIdentity::new(reports.checkpoint())?;

        let submission_digest = submissions
            .claim_digest(wire_client_id)
            .ok_or(PlanckError::InvalidState(
                "original submission claim is absent",
            ))?
            .to_owned();

        let book = ReconciledBook::rebuild(registry, reports)?;

        let order = book.get(wire_client_id).ok_or(PlanckError::InvalidState(
            "cancellation order is not registered",
        ))?;

        if !matches!(
            order.status(),
            OrderStatus::Working | OrderStatus::PartiallyFilled
        ) {
            return Err(PlanckError::InvalidState(
                "order has no observed working remainder",
            ));
        }

        let venue_order_id = order.venue_order_id().ok_or(PlanckError::InvalidState(
            "accepted venue order ID is unavailable",
        ))?;

        let observed_open_lots =
            order
                .open_lots()
                .filter(|quantity| *quantity > 0)
                .ok_or(PlanckError::InvalidState(
                    "no observed open quantity to cancel",
                ))?;

        let created_ms = unix_millis()?;

        let expires_ms = created_ms
            .checked_add(lifetime_ms)
            .ok_or(PlanckError::ClockFailure)?;

        let record = CancelRecord {
            version: CANCEL_PLAN_VERSION,
            identity,
            wire_client_id,
            venue_order_id,
            observed_open_lots,
            submission_digest,
            report_boundary: reports.checkpoint().next_report().get(),
            created_ms,
            expires_ms,
        };

        let digest = record.digest()?;

        Ok(Self { record, digest })
    }

    pub fn wire_client_id(&self) -> u64 {
        self.record.wire_client_id
    }

    pub fn venue_order_id(&self) -> u64 {
        self.record.venue_order_id
    }

    pub fn observed_open_lots(&self) -> u64 {
        self.record.observed_open_lots
    }

    pub fn report_boundary(&self) -> u64 {
        self.record.report_boundary
    }

    pub fn expires_ms(&self) -> u64 {
        self.record.expires_ms
    }

    pub fn digest(&self) -> &str {
        &self.digest
    }

    pub fn confirmation(&self) -> String {
        format!("APPROVE PAPER CANCEL {}", self.digest)
    }

    pub fn approve(self, confirmation: &str) -> Result<ApprovedCancelPlan, PlanckError> {
        let now_ms = unix_millis()?;

        self.record.validate_time(now_ms)?;

        if confirmation != self.confirmation() {
            return Err(PlanckError::ApprovalMismatch);
        }

        Ok(ApprovedCancelPlan {
            record: self.record,
            digest: self.digest,
            approved_ms: now_ms,
        })
    }
}

#[derive(Debug)]
pub struct ApprovedCancelPlan {
    pub(crate) record: CancelRecord,
    pub(crate) digest: String,
    pub(crate) approved_ms: u64,
}

impl ApprovedCancelPlan {
    pub fn wire_client_id(&self) -> u64 {
        self.record.wire_client_id
    }

    pub fn venue_order_id(&self) -> u64 {
        self.record.venue_order_id
    }

    pub fn digest(&self) -> &str {
        &self.digest
    }

    pub(crate) fn validate_at(&self, now_ms: u64) -> Result<(), PlanckError> {
        self.record.validate_time(self.approved_ms)?;
        self.record.validate_time(now_ms)?;

        if now_ms < self.approved_ms {
            return Err(PlanckError::ClockFailure);
        }

        if self.digest != self.record.digest()? {
            return Err(PlanckError::ApprovalMismatch);
        }

        Ok(())
    }
}
