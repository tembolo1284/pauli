//! Shared exact cash-cap calculations for the Coinbase pilot.
//!
//! The cap covers modeled cash requirements and observed
//! venue preview totals. It does not guarantee future fees.

use pauli_coinbase::authenticated::OrderPreview;
use pauli_intent::budget::PilotBudget;
use pauli_intent::decimal::ExactDecimal;
use serde::Serialize;
use serde_json::Value;

use crate::plan::PlanDraft;
use crate::{SubmitError, failure};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PilotCost {
    pub budget_cents: u64,
    pub limit_notional: String,
    pub rounded_notional_cents: u64,
    pub reserved_cents: u64,
    pub preview_total: String,
    pub preview_commission: String,
}

impl PilotCost {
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

pub(crate) fn validate_product(product: &str) -> Result<(), SubmitError> {
    if !matches!(product, "BTC-USD" | "ETH-USD") {
        return Err(failure("budget-bound pilot supports BTC-USD or ETH-USD"));
    }

    Ok(())
}

pub(crate) fn budget_from_cents(cents: u64) -> Result<PilotBudget, SubmitError> {
    PilotBudget::from_usd(&format!("{}.{:02}", cents / 100, cents % 100,)).map_err(convert)
}

pub(crate) fn retained_cost(
    plan: &PlanDraft,
    budget: PilotBudget,
) -> Result<PilotCost, SubmitError> {
    // Use the record retained inside the validated plan.
    // Do not reopen the original preview evidence file.
    let encoded = serde_json::to_value(plan).map_err(convert)?;

    let preview: OrderPreview =
        serde_json::from_value(encoded["evidence_record"]["preview"].clone()).map_err(convert)?;

    calculate_cost(plan, budget, &preview)
}

pub(crate) fn calculate_cost(
    plan: &PlanDraft,
    budget: PilotBudget,
    preview: &OrderPreview,
) -> Result<PilotCost, SubmitError> {
    validate_product(plan.product_id())?;

    if plan.historical_instrument()?.is_none() {
        return Err(failure(
            "budget-bound pilot requires historical execution units",
        ));
    }

    if !preview.has_clean_preview() {
        return Err(failure("pilot preview contains errors, warnings or no ID"));
    }

    let limit = &plan.payload()["order_configuration"]["limit_limit_gtc"];

    let quantity = decimal_field(limit, "base_size")?;
    let price = decimal_field(limit, "limit_price")?;

    let notional = quantity.checked_mul(price).map_err(convert)?;

    let budget_amount = budget.amount().map_err(convert)?;

    if notional.compare(budget_amount).map_err(convert)?.is_gt() {
        return Err(failure("limit notional exceeds requested cash budget"));
    }

    let rounded_notional_cents = ceil_cents(notional, budget.cents())?;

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
