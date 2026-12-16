//! Offline Coinbase limit-order preparation.
//!
//! Supported instruction: base-sized GTC limit order.
//!
//! This checks approval binding and configured quantity/notional caps.
//! It does not check balances, fees, live product flags, reservations,
//! authenticated portfolio access or spread-level risk.

use std::num::NonZeroU64;

use pauli_core::{OrderKind, Side, TimeInForce};
use serde::Serialize;

use crate::approval::RiskApproval;
use crate::intent::OrderIntent;
use crate::{IntentError, failure};

#[derive(Debug, Clone)]
pub struct ExecutionLimits {
    max_lots: NonZeroU64,
    max_quote_atoms: NonZeroU64,
    quote_scale: u32,
}

impl ExecutionLimits {
    /// quote_scale defines the configured quote-currency accounting unit.
    ///
    /// For USD, scale=2 means that max_quote_atoms is expressed in cents.
    pub fn new(
        max_lots: NonZeroU64,
        max_quote_atoms: NonZeroU64,
        quote_scale: u32,
    ) -> Result<Self, IntentError> {
        if quote_scale > 18 {
            return Err(failure("quote accounting scale exceeds 18"));
        }

        Ok(Self {
            max_lots,
            max_quote_atoms,
            quote_scale,
        })
    }
}

#[derive(Debug, Serialize)]
pub struct CoinbaseOrderPayload {
    client_order_id: String,
    product_id: String,
    side: &'static str,
    retail_portfolio_id: String,
    order_configuration: OrderConfiguration,
}

#[derive(Debug, Serialize)]
struct OrderConfiguration {
    limit_limit_gtc: LimitGtc,
}

#[derive(Debug, Serialize)]
struct LimitGtc {
    base_size: String,
    limit_price: String,
    post_only: bool,
}

#[derive(Debug)]
pub struct PreparedOrder {
    payload: CoinbaseOrderPayload,
    notional_quote_atoms: u64,
    quote_scale: u32,
}

impl PreparedOrder {
    pub fn payload(&self) -> &CoinbaseOrderPayload {
        &self.payload
    }

    /// Limit-price notional, rounded upward to the configured accounting
    /// unit. This excludes fees and is not a balance reservation.
    pub fn notional_quote_atoms(&self) -> u64 {
        self.notional_quote_atoms
    }

    pub fn quote_scale(&self) -> u32 {
        self.quote_scale
    }
}

pub fn prepare_order(
    intent: &OrderIntent,
    approval: &RiskApproval,
    limits: &ExecutionLimits,
    now: u64,
) -> Result<PreparedOrder, IntentError> {
    approval.validate(intent, now)?;

    let order = intent.order();
    let instrument = intent.instrument();

    if order.time_in_force() != TimeInForce::GoodTillCancelled {
        return Err(failure("only GTC limit orders are supported"));
    }

    let price = match order.kind() {
        OrderKind::Limit { price } => price,
        OrderKind::Market => {
            return Err(failure("market orders are not supported"));
        }
    };

    if order.quantity().lots() > limits.max_lots.get() {
        return Err(failure("order exceeds configured quantity limit"));
    }

    let mut numerator = u128::from(order.quantity().lots());

    for factor in [
        instrument.quantity_increment().atoms(),
        price.ticks(),
        instrument.price_increment().atoms(),
    ] {
        numerator = numerator
            .checked_mul(u128::from(factor))
            .ok_or_else(|| failure("notional calculation overflow"))?;
    }

    numerator = numerator
        .checked_mul(10_u128.pow(limits.quote_scale))
        .ok_or_else(|| failure("scaled notional calculation overflow"))?;

    let denominator =
        10_u128.pow(instrument.quantity_increment().scale() + instrument.price_increment().scale());

    let rounded = numerator / denominator + u128::from(numerator % denominator != 0);

    let notional_quote_atoms =
        u64::try_from(rounded).map_err(|_| failure("notional exceeds accounting range"))?;

    if notional_quote_atoms > limits.max_quote_atoms.get() {
        return Err(failure("order exceeds configured notional limit"));
    }

    let payload = CoinbaseOrderPayload {
        client_order_id: order.client_order_id().to_string(),
        product_id: instrument.destination_symbol().to_owned(),
        side: match order.side() {
            Side::Buy => "BUY",
            Side::Sell => "SELL",
        },
        retail_portfolio_id: intent.identity().portfolio_id().to_owned(),
        order_configuration: OrderConfiguration {
            limit_limit_gtc: LimitGtc {
                base_size: instrument.format_quantity(order.quantity()),
                limit_price: instrument.format_price(price),
                post_only: intent.post_only(),
            },
        },
    };

    Ok(PreparedOrder {
        payload,
        notional_quote_atoms,
        quote_scale: limits.quote_scale,
    })
}
