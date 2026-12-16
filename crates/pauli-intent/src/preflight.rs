//! Snapshot-based checks for the initial spot-buy preparation path.
//!
//! Balance rejection is returned as structured data.
//! Invalid evidence, unsupported instructions and other failed checks
//! remain errors.
//!
//! Passing does not reserve balances or authorize submission.

use std::cmp::Ordering;

use pauli_core::{OrderKind, Side};

use crate::approval::RiskApproval;
use crate::context::{PreflightContext, PreflightPolicy};
use crate::decimal::ExactDecimal;
use crate::intent::OrderIntent;
use crate::preparation::{ExecutionLimits, PreparedOrder, prepare_order};
use crate::{IntentError, failure};

#[derive(Debug)]
pub struct PreflightAssessment {
    pub prepared: PreparedOrder,
    pub required_currency: String,
    pub limit_notional: String,
    pub required_with_buffer: String,
    pub available_balance: String,
    pub trade_permission_available: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectionCode {
    InsufficientQuoteBalance,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreflightRejection {
    pub code: RejectionCode,
    pub currency: String,
    pub required_with_buffer: String,
    pub available_balance: String,
}

#[derive(Debug)]
pub enum PreflightDecision {
    Passed(Box<PreflightAssessment>),
    Rejected(PreflightRejection),
}

/// Compatibility wrapper for existing callers.
pub fn check_preflight(
    intent: &OrderIntent,
    approval: &RiskApproval,
    limits: &ExecutionLimits,
    context: &PreflightContext,
    policy: PreflightPolicy,
    now: u64,
) -> Result<PreflightAssessment, IntentError> {
    match evaluate_preflight(intent, approval, limits, context, policy, now)? {
        PreflightDecision::Passed(assessment) => Ok(*assessment),
        PreflightDecision::Rejected(rejection) => Err(failure(format!(
            "{:?}: required {} {}, available {} {}",
            rejection.code,
            rejection.required_with_buffer,
            rejection.currency,
            rejection.available_balance,
            rejection.currency,
        ))),
    }
}

pub fn evaluate_preflight(
    intent: &OrderIntent,
    approval: &RiskApproval,
    limits: &ExecutionLimits,
    context: &PreflightContext,
    policy: PreflightPolicy,
    now: u64,
) -> Result<PreflightDecision, IntentError> {
    if policy.max_snapshot_age_seconds == 0 || policy.max_snapshot_age_seconds > 300 {
        return Err(failure("snapshot age limit must be 1 to 300 seconds"));
    }

    if policy.fee_buffer_basis_points > 10_000 {
        return Err(failure("fee buffer exceeds supported policy range"));
    }

    for observed_at in [
        context.product_observed_at,
        context.permissions_observed_at,
        context.balances_observed_at,
    ] {
        let age = now
            .checked_sub(observed_at)
            .ok_or_else(|| failure("snapshot timestamp is in the future"))?;

        if age > policy.max_snapshot_age_seconds {
            return Err(failure("preflight snapshot is stale"));
        }
    }

    let prepared = prepare_order(intent, approval, limits, now)?;

    if intent.order().side() != Side::Buy {
        return Err(failure("snapshot preflight currently supports buys only"));
    }

    let rules = &context.product;
    let spec = intent.instrument();

    if rules.product_id != spec.destination_symbol()
        || format!("{}-{}", rules.base_currency, rules.quote_currency) != rules.product_id
    {
        return Err(failure("product evidence does not match intent"));
    }

    if rules.status != "online"
        || rules.is_disabled
        || rules.trading_disabled
        || rules.cancel_only
        || rules.view_only
        || rules.auction_mode
    {
        return Err(failure("product is not enabled for this execution policy"));
    }

    if rules.post_only && !intent.post_only() {
        return Err(failure("product requires post-only orders"));
    }

    if context.binding.portfolio_id != intent.identity().portfolio_id() {
        return Err(failure("permission portfolio does not match intent"));
    }

    if !context.binding.can_view {
        return Err(failure("portfolio evidence lacks View permission"));
    }

    if context.binding.can_transfer {
        return Err(failure("execution policy does not permit Transfer access"));
    }

    let observed_quantity_increment = positive(&rules.base_increment)?;
    let observed_price_increment = positive(&rules.price_increment)?;

    let local_quantity_increment = ExactDecimal::from_units(1, spec.quantity_increment())?;
    let local_price_increment = ExactDecimal::from_units(1, spec.price_increment())?;

    if observed_quantity_increment.compare(local_quantity_increment)? != Ordering::Equal
        || observed_price_increment.compare(local_price_increment)? != Ordering::Equal
    {
        return Err(failure("product increments changed from approved intent"));
    }

    let quantity =
        ExactDecimal::from_units(intent.order().quantity().lots(), spec.quantity_increment())?;

    let price = match intent.order().kind() {
        OrderKind::Limit { price } => {
            ExactDecimal::from_units(price.ticks(), spec.price_increment())?
        }
        OrderKind::Market => return Err(failure("limit price is required")),
    };

    let notional = quantity.checked_mul(price)?;

    within(
        quantity,
        positive(&rules.base_min_size)?,
        positive(&rules.base_max_size)?,
        "base quantity",
    )?;

    within(
        notional,
        positive(&rules.quote_min_size)?,
        positive(&rules.quote_max_size)?,
        "quote notional",
    )?;

    let required = notional.with_buffer(policy.fee_buffer_basis_points)?;

    let mut balance = None;

    for evidence in &context.balances {
        if evidence.portfolio_id != context.binding.portfolio_id {
            return Err(failure("balance evidence crosses portfolio scope"));
        }

        ExactDecimal::parse(&evidence.available)?;
        ExactDecimal::parse(&evidence.held)?;

        if evidence.currency == rules.quote_currency && balance.replace(evidence).is_some() {
            return Err(failure(
                "multiple quote balance records require aggregation",
            ));
        }
    }

    let balance = balance.ok_or_else(|| failure("required quote balance is missing"))?;

    let available = ExactDecimal::parse(&balance.available)?;

    if available.compare(required)? == Ordering::Less {
        return Ok(PreflightDecision::Rejected(PreflightRejection {
            code: RejectionCode::InsufficientQuoteBalance,
            currency: rules.quote_currency.clone(),
            required_with_buffer: required.to_string(),
            available_balance: available.to_string(),
        }));
    }

    Ok(PreflightDecision::Passed(Box::new(PreflightAssessment {
        prepared,
        required_currency: rules.quote_currency.clone(),
        limit_notional: notional.to_string(),
        required_with_buffer: required.to_string(),
        available_balance: available.to_string(),
        trade_permission_available: context.binding.can_trade,
    })))
}

fn positive(value: &str) -> Result<ExactDecimal, IntentError> {
    let value = ExactDecimal::parse(value)?;

    if value.is_zero() {
        return Err(failure("product constraint must be positive"));
    }

    Ok(value)
}

fn within(
    value: ExactDecimal,
    minimum: ExactDecimal,
    maximum: ExactDecimal,
    field: &str,
) -> Result<(), IntentError> {
    if minimum.compare(maximum)? == Ordering::Greater {
        return Err(failure("product minimum exceeds maximum"));
    }

    if value.compare(minimum)? == Ordering::Less || value.compare(maximum)? == Ordering::Greater {
        return Err(failure(format!("{field} violates product bounds")));
    }

    Ok(())
}
