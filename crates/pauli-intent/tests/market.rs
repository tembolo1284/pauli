use std::num::NonZeroU64;

use pauli_coinbase::book::TopOfBook;
use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::{InstrumentId, PriceTicks, Quantity, Side};
use pauli_intent::market::{MarketPolicy, check_post_only_limit, passive_limit};

fn spec() -> InstrumentSpec {
    InstrumentSpec::new(
        InstrumentId::new("CRYPTO:SPOT:BTC:USD").unwrap(),
        "BTC-USD",
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 8).unwrap(),
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 2).unwrap(),
        Quantity::new(1).unwrap(),
    )
    .unwrap()
}

fn book() -> TopOfBook {
    TopOfBook {
        product_id: "BTC-USD".to_owned(),
        bid_price: "100.00".to_owned(),
        ask_price: "100.02".to_owned(),
        bid_size: "1".to_owned(),
        ask_size: "1".to_owned(),
        venue_time_ms: 1_000,
        requested_at_ms: 1_000,
        received_at_ms: 1_100,
    }
}

fn policy() -> MarketPolicy {
    MarketPolicy {
        max_quote_age_ms: 1_000,
        max_round_trip_ms: 500,
        max_future_skew_ms: 100,
        max_spread_basis_points: 100,
    }
}

#[test]
fn passive_limits_use_exact_ticks_on_both_sides() {
    let spec = spec();
    let book = book();

    assert_eq!(
        passive_limit(&spec, &book, Side::Buy, 1, 1_200, policy())
            .unwrap()
            .ticks(),
        9_999
    );

    assert_eq!(
        passive_limit(&spec, &book, Side::Sell, 1, 1_200, policy())
            .unwrap()
            .ticks(),
        10_003
    );
}

#[test]
fn crossing_post_only_prices_are_rejected() {
    assert!(
        check_post_only_limit(
            &spec(),
            &book(),
            Side::Buy,
            PriceTicks::new(10_002).unwrap(),
            1_200,
            policy(),
        )
        .is_err()
    );

    assert!(
        check_post_only_limit(
            &spec(),
            &book(),
            Side::Sell,
            PriceTicks::new(10_000).unwrap(),
            1_200,
            policy(),
        )
        .is_err()
    );
}

#[test]
fn stale_destination_and_local_observations_are_rejected() {
    assert!(passive_limit(&spec(), &book(), Side::Buy, 1, 2_500, policy()).is_err());

    let mut stale = book();
    stale.venue_time_ms = 0;

    assert!(passive_limit(&spec(), &stale, Side::Buy, 1, 1_200, policy()).is_err());
}

#[test]
fn crossed_and_wide_books_are_rejected() {
    let mut crossed = book();
    crossed.ask_price = "99.99".to_owned();

    assert!(passive_limit(&spec(), &crossed, Side::Buy, 1, 1_200, policy()).is_err());

    let mut wide = book();
    wide.ask_price = "110.00".to_owned();

    assert!(passive_limit(&spec(), &wide, Side::Buy, 1, 1_200, policy()).is_err());
}

#[test]
fn fractional_ticks_and_future_clock_skew_are_rejected() {
    let mut fractional = book();
    fractional.bid_price = "100.001".to_owned();

    assert!(passive_limit(&spec(), &fractional, Side::Buy, 1, 1_200, policy()).is_err());

    let mut future = book();
    future.venue_time_ms = 1_500;

    assert!(passive_limit(&spec(), &future, Side::Buy, 1, 1_200, policy()).is_err());
}

#[test]
fn buy_offset_cannot_produce_zero_or_negative_price() {
    assert!(passive_limit(&spec(), &book(), Side::Buy, 10_000, 1_200, policy()).is_err());
}
