//! Final checks against supplied recent destination observations.
//!
//! The live adapter authenticates collection and coordinates cooperative
//! portfolio ownership. Historical units must still match the product.
//!
//! These checks do not reserve balances.

use std::cmp::Ordering;

use pauli_coinbase::book::TopOfBook;
use pauli_coinbase::parse_increment;
use pauli_intent::context::{PreflightContext, ProductRules};
use pauli_intent::decimal::ExactDecimal;

use crate::approval::ApprovedPlan;
use crate::plan::HistoricalInstrument;
use crate::transport::TransportMode;
use crate::{SubmitError, failure};

pub trait FinalValidator {
    fn check(
        &mut self,
        approved: &ApprovedPlan,
        mode: TransportMode,
        now_ms: u64,
    ) -> Result<(), SubmitError>;
}

#[derive(Debug, Clone)]
pub struct FinalSnapshot {
    pub context: PreflightContext,
    pub book: TopOfBook,
}

#[derive(Debug, Clone, Copy)]
pub struct FinalPolicy {
    pub max_snapshot_age_ms: u64,
    pub max_book_age_ms: u64,
    pub fee_buffer_basis_points: u32,
}

pub struct SnapshotValidator {
    pub snapshot: FinalSnapshot,
    pub policy: FinalPolicy,
}

impl FinalValidator for SnapshotValidator {
    fn check(
        &mut self,
        approved: &ApprovedPlan,
        mode: TransportMode,
        now_ms: u64,
    ) -> Result<(), SubmitError> {
        approved.validate(now_ms)?;

        if self.policy.max_snapshot_age_ms == 0
            || self.policy.max_snapshot_age_ms > 60_000
            || self.policy.max_book_age_ms == 0
            || self.policy.max_book_age_ms > 15_000
            || self.policy.fee_buffer_basis_points > 10_000
        {
            return Err(failure("invalid final-check policy"));
        }

        let context = &self.snapshot.context;
        let book = &self.snapshot.book;
        let plan = approved.plan();
        let payload = plan.payload();
        let product = &context.product;

        for observed_at in [
            context.product_observed_at,
            context.permissions_observed_at,
            context.balances_observed_at,
        ] {
            let observed_ms = observed_at
                .checked_mul(1_000)
                .ok_or_else(|| failure("snapshot timestamp overflow"))?;

            fresh(observed_ms, now_ms, self.policy.max_snapshot_age_ms)?;
        }

        fresh(book.received_at_ms, now_ms, self.policy.max_book_age_ms)?;

        if book.requested_at_ms > book.received_at_ms {
            return Err(failure("invalid book request timestamps"));
        }

        if book.venue_time_ms > now_ms {
            if book.venue_time_ms - now_ms > 2_000 {
                return Err(failure("destination clock exceeds tolerance"));
            }
        } else {
            fresh(book.venue_time_ms, now_ms, self.policy.max_book_age_ms)?;
        }

        if context.binding.portfolio_id != plan.portfolio_id()
            || !context.binding.can_view
            || context.binding.can_transfer
        {
            return Err(failure("final permission or portfolio check failed"));
        }

        if mode == TransportMode::Live && !context.binding.can_trade {
            return Err(failure("live execution requires Trade permission"));
        }

        if product.product_id != plan.product_id()
            || book.product_id != plan.product_id()
            || product.quote_currency != "USD"
            || format!("{}-{}", product.base_currency, product.quote_currency) != product.product_id
        {
            return Err(failure("final product identity mismatch"));
        }

        match plan.historical_instrument()? {
            Some(instrument) => check_historical_units(&instrument, product)?,
            None if mode == TransportMode::Live => {
                return Err(failure(
                    "live execution requires historical instrument metadata",
                ));
            }
            None => {}
        }

        if product.status != "online"
            || product.is_disabled
            || product.trading_disabled
            || product.cancel_only
            || product.view_only
            || product.auction_mode
        {
            return Err(failure("product is unavailable for execution"));
        }

        if payload["side"].as_str() != Some("BUY") {
            return Err(failure("final pilot policy supports buys only"));
        }

        let limit = &payload["order_configuration"]["limit_limit_gtc"];

        if limit["post_only"].as_bool() != Some(true) {
            return Err(failure("pilot execution requires post-only behavior"));
        }

        let quantity_text = limit["base_size"]
            .as_str()
            .ok_or_else(|| failure("missing base quantity"))?;

        let price_text = limit["limit_price"]
            .as_str()
            .ok_or_else(|| failure("missing limit price"))?;

        aligned(quantity_text, &product.base_increment)?;
        aligned(price_text, &product.price_increment)?;

        let quantity = decimal(quantity_text)?;
        let price = decimal(price_text)?;
        let notional = quantity.checked_mul(price).map_err(convert)?;

        bounds(
            quantity,
            decimal(&product.base_min_size)?,
            decimal(&product.base_max_size)?,
        )?;

        bounds(
            notional,
            decimal(&product.quote_min_size)?,
            decimal(&product.quote_max_size)?,
        )?;

        bounds(notional, decimal("1")?, decimal("25")?)?;

        let bid = decimal(&book.bid_price)?;
        let ask = decimal(&book.ask_price)?;

        if bid.is_zero()
            || bid.compare(ask).map_err(convert)? != Ordering::Less
            || price.compare(bid).map_err(convert)? == Ordering::Greater
        {
            return Err(failure("approved price is no longer passive"));
        }

        let required = notional
            .with_buffer(self.policy.fee_buffer_basis_points)
            .map_err(convert)?;

        let mut available = None;

        for balance in &context.balances {
            if balance.portfolio_id != plan.portfolio_id() {
                return Err(failure("balance evidence crosses portfolio scope"));
            }

            decimal(&balance.held)?;

            if balance.currency == product.quote_currency {
                if available.is_some() {
                    return Err(failure("multiple quote balances need aggregation"));
                }

                available = Some(decimal(&balance.available)?);
            }
        }

        let available = available.ok_or_else(|| failure("required balance is missing"))?;

        if available.compare(required).map_err(convert)? == Ordering::Less {
            return Err(failure("final available balance is insufficient"));
        }

        Ok(())
    }
}

fn check_historical_units(
    instrument: &HistoricalInstrument,
    product: &ProductRules,
) -> Result<(), SubmitError> {
    if instrument.product_id != product.product_id
        || decimal(&instrument.base_increment)? != decimal(&product.base_increment)?
        || decimal(&instrument.price_increment)? != decimal(&product.price_increment)?
    {
        return Err(failure(
            "current product increments differ from approved historical units",
        ));
    }

    // Match Coinbase's projection of the current base minimum into lots:
    // round the minimum upward, not the approved order quantity.
    let minimum = parse_increment(&product.base_min_size).map_err(convert)?;
    let lot = parse_increment(&product.base_increment).map_err(convert)?;
    let scale = minimum.scale().max(lot.scale());
    let n = u128::from(minimum.atoms()) * 10_u128.pow(scale - minimum.scale());
    let d = u128::from(lot.atoms()) * 10_u128.pow(scale - lot.scale());
    let lots = n / d + u128::from(n % d != 0);
    if lots != u128::from(instrument.minimum_lots) {
        return Err(failure(
            "current minimum lots differ from approved historical units",
        ));
    }
    Ok(())
}

fn fresh(observed: u64, now: u64, maximum_age: u64) -> Result<(), SubmitError> {
    let age = now
        .checked_sub(observed)
        .ok_or_else(|| failure("observation timestamp is in the future"))?;

    if age > maximum_age {
        return Err(failure("final observation is stale"));
    }

    Ok(())
}

fn aligned(value: &str, increment: &str) -> Result<(), SubmitError> {
    let value = parse_increment(value).map_err(convert)?;
    let increment = parse_increment(increment).map_err(convert)?;
    let scale = value.scale().max(increment.scale());

    let numerator = u128::from(value.atoms()) * 10_u128.pow(scale - value.scale());

    let denominator = u128::from(increment.atoms()) * 10_u128.pow(scale - increment.scale());

    if numerator % denominator != 0 {
        return Err(failure(
            "approved value is not aligned to current increments",
        ));
    }

    Ok(())
}

fn bounds(
    value: ExactDecimal,
    minimum: ExactDecimal,
    maximum: ExactDecimal,
) -> Result<(), SubmitError> {
    if minimum.is_zero()
        || minimum.compare(maximum).map_err(convert)? == Ordering::Greater
        || value.compare(minimum).map_err(convert)? == Ordering::Less
        || value.compare(maximum).map_err(convert)? == Ordering::Greater
    {
        return Err(failure("approved value violates current bounds"));
    }

    Ok(())
}

fn decimal(value: &str) -> Result<ExactDecimal, SubmitError> {
    ExactDecimal::parse(value).map_err(convert)
}

fn convert(error: impl std::fmt::Display) -> SubmitError {
    failure(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn instrument() -> HistoricalInstrument {
        serde_json::from_value(
            serde_json::from_str::<serde_json::Value>(include_str!(
                "../fixtures/preview-record.json"
            ))
            .unwrap()["instrument"]
                .clone(),
        )
        .unwrap()
    }

    fn product() -> ProductRules {
        serde_json::from_value(json!({
            "product_id": "BTC-USD",
            "base_currency": "BTC",
            "quote_currency": "USD",
            "base_increment": "0.000000010",
            "price_increment": "0.010",
            "base_min_size": "0.00000001",
            "base_max_size": "10",
            "quote_min_size": "1",
            "quote_max_size": "1000000",
            "status": "online",
            "is_disabled": false,
            "trading_disabled": false,
            "cancel_only": false,
            "limit_only": false,
            "post_only": false,
            "view_only": false,
            "auction_mode": false
        }))
        .unwrap()
    }

    #[test]
    fn equivalent_decimal_units_are_allowed() {
        assert!(check_historical_units(&instrument(), &product()).is_ok());
    }

    #[test]
    fn aligned_but_changed_units_are_rejected() {
        let mut changed = product();
        changed.base_increment = "0.00000002".to_owned();
        assert!(aligned("0.02", &changed.base_increment).is_ok());
        assert!(check_historical_units(&instrument(), &changed).is_err());

        let mut changed = product();
        changed.price_increment = "0.001".to_owned();
        assert!(aligned("99.99", &changed.price_increment).is_ok());
        assert!(check_historical_units(&instrument(), &changed).is_err());
    }

    #[test]
    fn changed_minimum_lots_are_rejected() {
        let mut changed = product();
        changed.base_min_size = "0.000000011".to_owned();
        assert!(check_historical_units(&instrument(), &changed).is_err());
    }
}
