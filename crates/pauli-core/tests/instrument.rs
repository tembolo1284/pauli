use std::num::NonZeroU64;

use pauli_core::instrument::{DecimalIncrement, InstrumentError, InstrumentSpec};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

fn increment(atoms: u64, scale: u32) -> DecimalIncrement {
    DecimalIncrement::new(NonZeroU64::new(atoms).unwrap(), scale).unwrap()
}

fn spec() -> InstrumentSpec {
    InstrumentSpec::new(
        InstrumentId::new("CRYPTO:SPOT:BTC:USD").unwrap(),
        "BTC-USD",
        increment(100, 8),
        increment(1, 2),
        Quantity::new(10).unwrap(),
    )
    .unwrap()
}

fn order(instrument: &str, lots: u64) -> NewOrder {
    NewOrder::new(
        ClientOrderId::new("order-1").unwrap(),
        InstrumentId::new(instrument).unwrap(),
        Side::Buy,
        Quantity::new(lots).unwrap(),
        OrderKind::Limit {
            price: PriceTicks::new(9_000_000).unwrap(),
        },
        TimeInForce::GoodTillCancelled,
    )
}

#[test]
fn crypto_quantity_and_price_format_exactly() {
    let spec = spec();

    assert_eq!(
        spec.format_quantity(Quantity::new(1_000).unwrap()),
        "0.00100000"
    );

    assert_eq!(
        spec.format_price(PriceTicks::new(9_000_000).unwrap()),
        "90000.00"
    );
}

#[test]
fn decimal_formatting_preserves_leading_fractional_zeros() {
    assert_eq!(increment(1, 8).format_count(1), "0.00000001");
    assert_eq!(increment(25, 2).format_count(3), "0.75");
    assert_eq!(increment(1, 0).format_count(12), "12");
    assert_eq!(increment(1, 2).format_count(0), "0.00");
}

#[test]
fn largest_integer_factors_do_not_overflow() {
    let value = increment(u64::MAX, 0).format_count(u64::MAX);
    let expected = (u128::from(u64::MAX) * u128::from(u64::MAX)).to_string();

    assert_eq!(value, expected);
}

#[test]
fn unsupported_scale_is_rejected() {
    assert_eq!(
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 19),
        Err(InstrumentError::InvalidScale)
    );
}

#[test]
fn minimum_quantity_boundary_is_enforced() {
    let spec = spec();

    assert!(
        spec.validate_order(&order("CRYPTO:SPOT:BTC:USD", 10))
            .is_ok()
    );

    assert_eq!(
        spec.validate_order(&order("CRYPTO:SPOT:BTC:USD", 9)),
        Err(InstrumentError::BelowMinimumQuantity {
            minimum_lots: 10,
            received_lots: 9,
        })
    );
}

#[test]
fn metadata_cannot_validate_another_instrument() {
    assert_eq!(
        spec().validate_order(&order("CRYPTO:SPOT:ETH:USD", 10)),
        Err(InstrumentError::WrongInstrument)
    );
}

#[test]
fn blank_destination_symbol_is_rejected() {
    let result = InstrumentSpec::new(
        InstrumentId::new("CRYPTO:SPOT:BTC:USD").unwrap(),
        "  ",
        increment(100, 8),
        increment(1, 2),
        Quantity::new(1).unwrap(),
    );

    assert_eq!(result, Err(InstrumentError::EmptyDestinationSymbol));
}
