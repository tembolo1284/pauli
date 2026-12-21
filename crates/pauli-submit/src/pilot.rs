//! Exact-payload review for the initial Coinbase pilot.
//!
//! A review is never a live order authorization.
//! The reviewed plan is always OfflineOnly.

use std::path::Path;

use pauli_coinbase::authenticated::OrderPreview;
use pauli_intent::budget::PilotBudget;

use crate::account_lock::PortfolioLease;
use crate::admission::inspect_portfolio;
use crate::plan::{PlanDraft, PlanMode};
use crate::{SubmitError, failure};

pub(crate) mod cost;

pub use cost::PilotCost;

#[cfg(feature = "live-trading")]
pub mod venue;

const MAX_EVIDENCE_AGE_MS: u64 = 60_000;
const REVIEW_LIFETIME_MS: u64 = 30_000;

#[derive(Debug, Clone)]
pub struct PilotReview {
    plan: PlanDraft,
    budget: PilotBudget,
    retained_cost: PilotCost,
}

impl PilotReview {
    pub fn load(
        evidence: impl AsRef<Path>,
        expected_product: &str,
        budget_usd: &str,
        now_ms: u64,
    ) -> Result<Self, SubmitError> {
        cost::validate_product(expected_product)?;

        let budget =
            PilotBudget::from_usd(budget_usd).map_err(|error| failure(error.to_string()))?;

        let plan = PlanDraft::from_preview_evidence(
            evidence,
            PlanMode::OfflineOnly,
            now_ms,
            MAX_EVIDENCE_AGE_MS,
            REVIEW_LIFETIME_MS,
        )?;

        if plan.product_id() != expected_product {
            return Err(failure(
                "preview product differs from requested pilot product",
            ));
        }

        let retained_cost = cost::retained_cost(&plan, budget)?;

        Ok(Self {
            plan,
            budget,
            retained_cost,
        })
    }

    pub fn plan(&self) -> &PlanDraft {
        &self.plan
    }

    pub fn retained_cost(&self) -> &PilotCost {
        &self.retained_cost
    }

    pub fn validate(&self, now_ms: u64) -> Result<(), SubmitError> {
        if self.plan.mode() != PlanMode::OfflineOnly {
            return Err(failure("pilot rehearsal requires OfflineOnly mode"));
        }

        self.plan.validate(now_ms)
    }

    pub fn check_preview(&self, preview: &OrderPreview) -> Result<PilotCost, SubmitError> {
        cost::calculate_cost(&self.plan, self.budget, preview)
    }

    /// Inspect the actual live claim directory without
    /// creating or consuming a claim.
    pub fn check_local_admission(
        &self,
        claim_directory: impl AsRef<Path>,
        lease: &PortfolioLease,
        now_ms: u64,
    ) -> Result<(), SubmitError> {
        self.validate(now_ms)?;

        if lease.portfolio_id() != self.plan.portfolio_id() {
            return Err(failure("portfolio lease does not match pilot review"));
        }

        let report = inspect_portfolio(claim_directory, lease, PlanMode::SupervisedLive)?;

        if report
            .attempts
            .iter()
            .any(|attempt| attempt.client_order_id == self.plan.client_order_id())
        {
            return Err(failure("pilot client-order ID has already been claimed"));
        }

        if !report.is_clear() {
            return Err(failure(
                "unresolved local portfolio attempts block pilot rehearsal",
            ));
        }

        Ok(())
    }
}
