//! Exact-payload review for the initial Coinbase pilot.
//!
//! A review is never a live order authorization.
//! The reviewed plan is always OfflineOnly.

use std::path::Path;

use pauli_coinbase::authenticated::OrderPreview;
use pauli_intent::budget::PilotBudget;
use pauli_intent::decimal::ExactDecimal;
use serde::Serialize;
use serde_json::Value;

use crate::account_lock::PortfolioLease;
use crate::admission::inspect_portfolio;
use crate::plan::{PlanDraft, PlanMode};
use crate::{SubmitError, failure};

#[cfg(feature = "live-trading")]
pub mod venue;

const MAX_EVIDENCE_AGE_MS: u64 = 60_000;
const REVIEW_LIFETIME_MS: u64 = 30_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PilotCost {
    pub budget_cents: u64,
    pub limit_notional: String,
    pub rounded_notional_cents: u64,
    pub reserved_cents: u64,
    pub preview_total: String,
    pub preview_commission: String,
}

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
        validate_product(expected_product)?;

        let budget = PilotBudget::from_usd(budget_usd).map_err(convert)?;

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

        // Read the retained record from the validated plan,
        // rather than reopening the original evidence file.
        let encoded = serde_json::to_value(&plan).map_err(convert)?;

        let preview: OrderPreview =
            serde_json::from_value(encoded["evidence_record"]["preview"].clone())
                .map_err(convert)?;

        let retained_cost = calculate_cost(&plan, budget, &preview)?;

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
        calculate_cost(&self.plan, self.budget, preview)
    }

    /// Check the actual live claim directory, even though
    /// the reviewed plan itself is OfflineOnly.
    ///
    /// This method never creates or consumes a claim.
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

impl PilotCost {
    /// The available quote balance must cover both the
    /// rounded modeled reserve and the venue total.
    pub fn check_available(&self, available_usd: &str) -> Result<(), SubmitError> {
        let available = decimal(available_usd)?;

        let reserved = cents_amount(self.reserved_cents)?;
        let venue_total = decimal(&self.preview_total)?;

        if available.compare(reserved).map_err(convert)?.is_lt()
            || available.compare(venue_total).map_err(convert)?.is_lt()
        {
            return Err(failure(
                "available USD cannot cover the pilot cash requirement",
            ));
        }

        Ok(())
    }
}

fn validate_product(product: &str) -> Result<(), SubmitError> {
    if !matches!(product, "BTC-USD" | "ETH-USD") {
        return Err(failure("pilot rehearsal supports BTC-USD or ETH-USD"));
    }

    Ok(())
}

fn calculate_cost(
    plan: &PlanDraft,
    budget: PilotBudget,
    preview: &OrderPreview,
) -> Result<PilotCost, SubmitError> {
    if !preview.has_clean_preview() {
        return Err(failure("pilot preview contains errors, warnings or no ID"));
    }

    let configuration = &plan.payload()["order_configuration"]["limit_limit_gtc"];

    let quantity = decimal_field(configuration, "base_size")?;
    let price = decimal_field(configuration, "limit_price")?;

    let notional = quantity.checked_mul(price).map_err(convert)?;

    let budget_amount = budget.amount().map_err(convert)?;

    if notional.compare(budget_amount).map_err(convert)?.is_gt() {
        return Err(failure("limit notional exceeds requested cash budget"));
    }

    let rounded_notional_cents = ceil_cents(notional, budget.cents())?;

    // Round the notional upward first, then the modeled
    // 1% fee reserve upward to whole cents.
    let fee_cents = rounded_notional_cents.div_ceil(100);

    let reserved_cents = rounded_notional_cents
        .checked_add(fee_cents)
        .ok_or_else(|| failure("pilot reserve overflow"))?;

    if reserved_cents > budget.cents() {
        return Err(failure(
            "rounded modeled reserve exceeds requested cash budget",
        ));
    }

    let commission = decimal(
        preview
            .commission_total
            .as_deref()
            .ok_or_else(|| failure("missing preview commission"))?,
    )?;

    let total = decimal(
        preview
            .order_total
            .as_deref()
            .ok_or_else(|| failure("missing preview total"))?,
    )?;

    if total.is_zero() {
        return Err(failure("preview order total is zero"));
    }

    let allowed_fee = notional.checked_mul(decimal("0.01")?).map_err(convert)?;

    if commission.compare(allowed_fee).map_err(convert)?.is_gt() {
        return Err(failure(
            "preview commission exceeds modeled 1% fee allowance",
        ));
    }

    if total.compare(budget_amount).map_err(convert)?.is_gt() {
        return Err(failure("venue preview total exceeds requested cash budget"));
    }

    Ok(PilotCost {
        budget_cents: budget.cents(),
        limit_notional: notional.to_string(),
        rounded_notional_cents,
        reserved_cents,
        preview_total: total.to_string(),
        preview_commission: commission.to_string(),
    })
}

/// Small bounded integer binary search. No floating-point
/// conversions or rounding through f64 are permitted.
fn ceil_cents(value: ExactDecimal, maximum: u64) -> Result<u64, SubmitError> {
    if value
        .compare(cents_amount(maximum)?)
        .map_err(convert)?
        .is_gt()
    {
        return Err(failure("amount exceeds permitted cent range"));
    }

    let mut low = 0;
    let mut high = maximum;

    while low < high {
        let middle = low + (high - low) / 2;

        if value
            .compare(cents_amount(middle)?)
            .map_err(convert)?
            .is_gt()
        {
            low = middle + 1;
        } else {
            high = middle;
        }
    }

    Ok(low)
}

fn cents_amount(cents: u64) -> Result<ExactDecimal, SubmitError> {
    decimal(&format!("{}.{:02}", cents / 100, cents % 100,))
}

fn decimal_field(value: &Value, name: &str) -> Result<ExactDecimal, SubmitError> {
    decimal(
        value[name]
            .as_str()
            .ok_or_else(|| failure(format!("missing decimal field {name}")))?,
    )
}

fn decimal(value: &str) -> Result<ExactDecimal, SubmitError> {
    ExactDecimal::parse(value).map_err(convert)
}

fn convert(error: impl std::fmt::Display) -> SubmitError {
    failure(error.to_string())
}
