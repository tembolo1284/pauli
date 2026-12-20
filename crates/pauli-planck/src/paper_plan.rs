//! Exact, expiring authorization for supervised Planck paper orders.
//!
//! Local operator confirmation is not authenticated risk approval.

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use pauli_core::lifecycle::OrderStatus;
use pauli_core::venue::ExecutionEnvironment;

use crate::{
    OrderBinding, OrderRegistry, PlanckError,
    ReconciledBook, ReportCheckpoint, ReportJournal,
};

pub const MAX_PLAN_LIFETIME_MS: u64 = 30_000;

const PLAN_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SessionIdentity {
    environment: String,
    instance_id: String,
    account_id: String,
    portfolio_id: String,
    client_id: u16,
    epoch: u64,
}

impl SessionIdentity {
    pub(crate) fn new(
        checkpoint: &ReportCheckpoint,
    ) -> Result<Self, PlanckError> {
        let scope = checkpoint.scope();

        crate::validate_scope(scope)?;

        if !matches!(
            scope.environment(),
            ExecutionEnvironment::Paper
        ) {
            return Err(PlanckError::InvalidScope);
        }

        Ok(Self {
            environment: "paper".to_owned(),
            instance_id: scope.instance_id().to_string(),
            account_id: scope.account_id().to_string(),
            portfolio_id: scope.portfolio_id().to_string(),
            client_id: checkpoint.client_id().get(),
            epoch: checkpoint.epoch().get(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlanRecord {
    pub(crate) version: u32,
    pub(crate) identity: SessionIdentity,
    pub(crate) wire_client_id: u64,
    pub(crate) binding_digest: String,
    pub(crate) report_boundary: u64,
    pub(crate) created_ms: u64,
    pub(crate) expires_ms: u64,
}

impl PlanRecord {
    pub(crate) fn digest(&self) -> Result<String, PlanckError> {
        digest(
            b"pauli-planck-paper-plan-v1",
            &serde_json::to_vec(self)?,
        )
    }

    pub(crate) fn validate_time(
        &self,
        now_ms: u64,
    ) -> Result<(), PlanckError> {
        if self.version != PLAN_VERSION {
            return Err(PlanckError::ApprovalMismatch);
        }

        let lifetime = self.expires_ms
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
        registry: &OrderRegistry,
        reports: &ReportJournal,
    ) -> Result<(), PlanckError> {
        registry.validate_reports(reports)?;

        if self.identity
            != SessionIdentity::new(reports.checkpoint())?
        {
            return Err(PlanckError::IdentityMismatch);
        }

        let binding = registry.get(self.wire_client_id)
            .ok_or(PlanckError::InvalidState(
                "paper plan references an unregistered order",
            ))?;

        if self.binding_digest != binding_digest(binding)? {
            return Err(PlanckError::ApprovalMismatch);
        }

        if self.report_boundary < binding.first_report()
            || self.report_boundary
                > reports.checkpoint().next_report().get()
        {
            return Err(PlanckError::InvalidState(
                "invalid paper plan report boundary",
            ));
        }

        Ok(())
    }
}

#[derive(Debug)]
pub struct PaperPlan {
    record: PlanRecord,
    digest: String,
}

impl PaperPlan {
    /// Prepare a plan for an already registered order.
    ///
    /// This performs no network I/O and creates no send claim.
    pub fn prepare(
        registry: &OrderRegistry,
        reports: &ReportJournal,
        wire_client_id: u64,
        lifetime_ms: u64,
    ) -> Result<Self, PlanckError> {
        if lifetime_ms == 0
            || lifetime_ms > MAX_PLAN_LIFETIME_MS
        {
            return Err(PlanckError::InvalidState(
                "invalid paper plan lifetime",
            ));
        }

        let identity =
            SessionIdentity::new(reports.checkpoint())?;

        let book = ReconciledBook::rebuild(
            registry,
            reports,
        )?;

        let order = book.get(wire_client_id).ok_or(
            PlanckError::InvalidState(
                "paper order is not registered",
            ),
        )?;

        if order.status() != OrderStatus::Created {
            return Err(PlanckError::InvalidState(
                "order already has observed venue disposition",
            ));
        }

        let created_ms = unix_millis()?;

        let expires_ms = created_ms
            .checked_add(lifetime_ms)
            .ok_or(PlanckError::ClockFailure)?;

        let record = PlanRecord {
            version: PLAN_VERSION,
            identity,
            wire_client_id,
            binding_digest: binding_digest(order.binding())?,
            report_boundary:
                reports.checkpoint().next_report().get(),
            created_ms,
            expires_ms,
        };

        let digest = record.digest()?;

        Ok(Self { record, digest })
    }

    pub fn wire_client_id(&self) -> u64 {
        self.record.wire_client_id
    }

    pub fn digest(&self) -> &str {
        &self.digest
    }

    pub fn expires_ms(&self) -> u64 {
        self.record.expires_ms
    }

    pub fn report_boundary(&self) -> u64 {
        self.record.report_boundary
    }

    pub fn confirmation(&self) -> String {
        format!("APPROVE PAPER ORDER {}", self.digest)
    }

    /// Convert exact local operator confirmation into an
    /// expiring, single-use in-memory authorization.
    pub fn approve(
        self,
        confirmation: &str,
    ) -> Result<ApprovedPaperPlan, PlanckError> {
        let now_ms = unix_millis()?;

        self.record.validate_time(now_ms)?;

        if confirmation != self.confirmation() {
            return Err(PlanckError::ApprovalMismatch);
        }

        Ok(ApprovedPaperPlan {
            record: self.record,
            digest: self.digest,
            approved_ms: now_ms,
        })
    }
}

#[derive(Debug)]
pub struct ApprovedPaperPlan {
    pub(crate) record: PlanRecord,
    pub(crate) digest: String,
    pub(crate) approved_ms: u64,
}

impl ApprovedPaperPlan {
    pub fn wire_client_id(&self) -> u64 {
        self.record.wire_client_id
    }

    pub fn digest(&self) -> &str {
        &self.digest
    }

    pub fn expires_ms(&self) -> u64 {
        self.record.expires_ms
    }

    pub(crate) fn validate_at(
        &self,
        now_ms: u64,
    ) -> Result<(), PlanckError> {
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

pub(crate) fn unix_millis() -> Result<u64, PlanckError> {
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| PlanckError::ClockFailure)?;

    u64::try_from(duration.as_millis())
        .map_err(|_| PlanckError::ClockFailure)
}

fn binding_digest(
    binding: &OrderBinding,
) -> Result<String, PlanckError> {
    let bytes =
        serde_json::to_vec(&binding.to_record())?;

    digest(b"pauli-planck-order-binding-v1", &bytes)
}

fn digest(
    domain: &[u8],
    contents: &[u8],
) -> Result<String, PlanckError> {
    let mut hasher = Sha256::new();

    hasher.update(domain);
    hasher.update(b"\n");
    hasher.update(contents);

    Ok(format!("{:x}", hasher.finalize()))
}
