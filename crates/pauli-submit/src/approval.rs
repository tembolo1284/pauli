//! Explicit local operator confirmation.
//!
//! Approval is a local audit record, not cryptographic
//! authentication or an authenticated riskrt decision.
//!
//! Budget-bound approvals additionally bind the modeled
//! cash cap to the exact plan confirmation.

use std::path::Path;

use pauli_coinbase::authenticated::OrderPreview;
use pauli_core::ClientOrderId;
use pauli_intent::budget::PilotBudget;
use serde::{Deserialize, Serialize};

use crate::pilot::{PilotCost, cost};
use crate::plan::PlanDraft;
use crate::{SubmitError, failure, read_json, write_new};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovedPlan {
    plan: PlanDraft,
    operator_label: String,
    approved_at_ms: u64,
    confirmation: String,

    // Legacy approvals omit this field entirely.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cash_budget_cents: Option<u64>,
}

impl ApprovedPlan {
    /// Preserve the original approval API for existing
    /// workflows, tests and historical integrations.
    pub fn approve(
        plan: PlanDraft,
        operator_label: &str,
        confirmation: &str,
        now_ms: u64,
    ) -> Result<Self, SubmitError> {
        Self::create(plan, operator_label, confirmation, now_ms, None)
    }

    /// Confirmation must bind both the exact plan digest
    /// and the selected integer-cent cash requirement.
    pub fn budget_confirmation_text(plan: &PlanDraft, budget: PilotBudget) -> String {
        format!(
            "{} WITH CASH CAP {} USD CENTS",
            plan.confirmation_text(),
            budget.cents(),
        )
    }

    pub fn approve_budgeted(
        plan: PlanDraft,
        operator_label: &str,
        budget: PilotBudget,
        confirmation: &str,
        now_ms: u64,
    ) -> Result<Self, SubmitError> {
        Self::create(
            plan,
            operator_label,
            confirmation,
            now_ms,
            Some(budget.cents()),
        )
    }

    fn create(
        plan: PlanDraft,
        operator_label: &str,
        confirmation: &str,
        now_ms: u64,
        cash_budget_cents: Option<u64>,
    ) -> Result<Self, SubmitError> {
        let approved = Self {
            plan,
            operator_label: operator_label.to_owned(),
            approved_at_ms: now_ms,
            confirmation: confirmation.to_owned(),
            cash_budget_cents,
        };

        approved.validate(now_ms)?;

        Ok(approved)
    }

    pub fn validate(&self, now_ms: u64) -> Result<(), SubmitError> {
        self.plan.validate(now_ms)?;

        self.plan.validate(self.approved_at_ms)?;

        ClientOrderId::new(self.operator_label.clone())
            .map_err(|_| failure("invalid operator audit label"))?;

        if self.approved_at_ms > now_ms {
            return Err(failure("invalid operator approval timestamp"));
        }

        let expected = match self.cash_budget()? {
            Some(budget) => {
                // Reproduce the retained cash requirement whenever
                // the approval is validated, including recovery.
                cost::retained_cost(&self.plan, budget)?;

                Self::budget_confirmation_text(&self.plan, budget)
            }

            None => self.plan.confirmation_text(),
        };

        if self.confirmation != expected {
            return Err(failure(
                "confirmation does not match the exact plan or cash cap",
            ));
        }

        Ok(())
    }

    pub fn plan(&self) -> &PlanDraft {
        &self.plan
    }

    pub fn cash_budget_cents(&self) -> Option<u64> {
        self.cash_budget_cents
    }

    fn cash_budget(&self) -> Result<Option<PilotBudget>, SubmitError> {
        self.cash_budget_cents
            .map(cost::budget_from_cents)
            .transpose()
    }

    pub fn budgeted_retained_cost(&self) -> Result<Option<PilotCost>, SubmitError> {
        self.cash_budget()?
            .map(|budget| cost::retained_cost(&self.plan, budget))
            .transpose()
    }

    pub fn budgeted_preview_cost(
        &self,
        preview: &OrderPreview,
    ) -> Result<Option<PilotCost>, SubmitError> {
        self.cash_budget()?
            .map(|budget| cost::calculate_cost(&self.plan, budget, preview))
            .transpose()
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
