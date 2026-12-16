//! Explicit local operator confirmation.
//!
//! This is an audit record under the local operator's trust boundary.
//! It is not cryptographic authentication or a riskrt decision.

use std::path::Path;

use pauli_core::ClientOrderId;
use serde::{Deserialize, Serialize};

use crate::plan::PlanDraft;
use crate::{SubmitError, failure, read_json, write_new};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovedPlan {
    plan: PlanDraft,
    operator_label: String,
    approved_at_ms: u64,
    confirmation: String,
}

impl ApprovedPlan {
    pub fn approve(
        plan: PlanDraft,
        operator_label: &str,
        confirmation: &str,
        now_ms: u64,
    ) -> Result<Self, SubmitError> {
        plan.validate(now_ms)?;

        ClientOrderId::new(operator_label).map_err(|_| failure("invalid operator audit label"))?;

        if confirmation != plan.confirmation_text() {
            return Err(failure("confirmation does not match the exact plan"));
        }

        Ok(Self {
            plan,
            operator_label: operator_label.to_owned(),
            approved_at_ms: now_ms,
            confirmation: confirmation.to_owned(),
        })
    }

    pub fn validate(&self, now_ms: u64) -> Result<(), SubmitError> {
        self.plan.validate(now_ms)?;
        self.plan.validate(self.approved_at_ms)?;

        ClientOrderId::new(self.operator_label.clone())
            .map_err(|_| failure("invalid operator audit label"))?;

        if self.approved_at_ms > now_ms || self.confirmation != self.plan.confirmation_text() {
            return Err(failure("invalid operator approval record"));
        }

        Ok(())
    }

    pub fn plan(&self) -> &PlanDraft {
        &self.plan
    }

    pub fn save_new(&self, path: impl AsRef<Path>) -> Result<(), SubmitError> {
        let value =
            serde_json::to_value(self).map_err(|_| failure("cannot encode approved plan"))?;

        write_new(path.as_ref(), &value)
    }

    pub fn load(path: impl AsRef<Path>, now_ms: u64) -> Result<Self, SubmitError> {
        let approved: Self = serde_json::from_value(read_json(path.as_ref())?)
            .map_err(|_| failure("invalid approved plan schema"))?;

        approved.validate(now_ms)?;
        Ok(approved)
    }
}
