//! Market-aware passive limit selection.
//!
//! A passive price relative to an observation may become marketable
//! before it reaches the destination. Post-only behavior must still
//! be enforced by the venue.

use pauli_coinbase::book::TopOfBook;
use pauli_coinbase::parse_increment;
use pauli_core::instrument::InstrumentSpec;
use pauli_core::{PriceTicks, Side};

use crate::{IntentError, failure};

#[derive(Debug, Clone, Copy)]
pub struct MarketPolicy {
    pub max_quote_age_ms: u64,
    pub max_round_trip_ms: u64,
    pub max_future_skew_ms: u64,
    pub max_spread_basis_points: u32,
}

/// Selects bid minus offset ticks for buys, ask plus offset for sells.
pub fn passive_limit(
    spec: &InstrumentSpec,
    book: &TopOfBook,
    side: Side,
    offset_ticks: u64,
    now_ms: u64,
    policy: MarketPolicy,
) -> Result<PriceTicks, IntentError> {
    let (bid, ask) = checked_book(spec, book, now_ms, policy)?;

    let selected = match side {
        Side::Buy => bid
            .checked_sub(offset_ticks)
            .ok_or_else(|| failure("passive buy price underflow"))?,
        Side::Sell => ask
            .checked_add(offset_ticks)
            .ok_or_else(|| failure("passive sell price overflow"))?,
    };

    PriceTicks::new(selected).map_err(|error| failure(error.to_string()))
}

pub fn check_post_only_limit(
    spec: &InstrumentSpec,
    book: &TopOfBook,
    side: Side,
    price: PriceTicks,
    now_ms: u64,
    policy: MarketPolicy,
) -> Result<(), IntentError> {
    let (bid, ask) = checked_book(spec, book, now_ms, policy)?;

    let crosses = match side {
        Side::Buy => price.ticks() >= ask,
        Side::Sell => price.ticks() <= bid,
    };

    if crosses {
        return Err(failure("post-only limit crosses the observed market"));
    }

    Ok(())
}

fn checked_book(
    spec: &InstrumentSpec,
    book: &TopOfBook,
    now_ms: u64,
    policy: MarketPolicy,
) -> Result<(u64, u64), IntentError> {
    if policy.max_quote_age_ms == 0
        || policy.max_round_trip_ms == 0
        || policy.max_spread_basis_points == 0
    {
        return Err(failure("market policy limits must be positive"));
    }

    if book.product_id != spec.destination_symbol() {
        return Err(failure("book product does not match instrument"));
    }

    let round_trip = book
        .received_at_ms
        .checked_sub(book.requested_at_ms)
        .ok_or_else(|| failure("invalid book request timestamps"))?;

    if round_trip > policy.max_round_trip_ms {
        return Err(failure("book request exceeded latency limit"));
    }

    let receipt_age = now_ms
        .checked_sub(book.received_at_ms)
        .ok_or_else(|| failure("book receipt timestamp is in the future"))?;

    if receipt_age > policy.max_quote_age_ms {
        return Err(failure("locally retained book is stale"));
    }

    if book.venue_time_ms > now_ms {
        if book.venue_time_ms - now_ms > policy.max_future_skew_ms {
            return Err(failure("destination timestamp exceeds clock tolerance"));
        }
    } else if now_ms - book.venue_time_ms > policy.max_quote_age_ms {
        return Err(failure("destination book is stale"));
    }

    let bid = exact_price_ticks(&book.bid_price, spec)?;
    let ask = exact_price_ticks(&book.ask_price, spec)?;

    if bid >= ask {
        return Err(failure("locked or crossed book is unsupported"));
    }

    let spread = u128::from(ask - bid) * 10_000;
    let permitted = u128::from(bid) * u128::from(policy.max_spread_basis_points);

    if spread > permitted {
        return Err(failure("observed spread exceeds policy"));
    }

    Ok((bid, ask))
}

pub(crate) fn exact_price_ticks(value: &str, spec: &InstrumentSpec) -> Result<u64, IntentError> {
    let value = parse_increment(value).map_err(|_| failure("invalid book price"))?;

    let increment = spec.price_increment();
    let scale = value.scale().max(increment.scale());

    let numerator = u128::from(value.atoms()) * 10_u128.pow(scale - value.scale());

    let denominator = u128::from(increment.atoms()) * 10_u128.pow(scale - increment.scale());

    if numerator % denominator != 0 {
        return Err(failure("book price is not aligned to instrument ticks"));
    }

    let ticks = u64::try_from(numerator / denominator)
        .map_err(|_| failure("book price exceeds internal range"))?;

    if ticks == 0 {
        return Err(failure("book price must be positive"));
    }

    Ok(ticks)
}

pub mod ioc;
pub mod ioc_policy;

pub mod passive;

pub mod sell;
pub mod spot_policy;
