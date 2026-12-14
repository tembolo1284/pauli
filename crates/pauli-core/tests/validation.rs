use pauli_core::{
    ClientOrderId, InstrumentId, MAX_CLIENT_ORDER_ID_LEN, MAX_INSTRUMENT_ID_LEN, PriceTicks,
    Quantity, ValidationError,
};

#[test]
fn identifiers_accept_canonical_ascii_keys() {
    let client = ClientOrderId::new("pauli:20261213-0001").unwrap();
    let instrument = InstrumentId::new("US:ETF:SPY").unwrap();

    assert_eq!(client.as_str(), "pauli:20261213-0001");
    assert_eq!(instrument.as_str(), "US:ETF:SPY");
}

#[test]
fn identifiers_reject_empty_values() {
    assert!(matches!(
        ClientOrderId::new(""),
        Err(ValidationError::EmptyIdentifier { .. })
    ));

    assert!(matches!(
        InstrumentId::new(""),
        Err(ValidationError::EmptyIdentifier { .. })
    ));
}

#[test]
fn identifiers_enforce_length_boundaries() {
    assert!(ClientOrderId::new("a".repeat(MAX_CLIENT_ORDER_ID_LEN)).is_ok());

    assert!(matches!(
        ClientOrderId::new("a".repeat(MAX_CLIENT_ORDER_ID_LEN + 1)),
        Err(ValidationError::IdentifierTooLong { .. })
    ));

    assert!(InstrumentId::new("a".repeat(MAX_INSTRUMENT_ID_LEN)).is_ok());

    assert!(matches!(
        InstrumentId::new("a".repeat(MAX_INSTRUMENT_ID_LEN + 1)),
        Err(ValidationError::IdentifierTooLong { .. })
    ));
}

#[test]
fn identifiers_reject_whitespace_controls_and_non_ascii() {
    for value in ["order 1", "order\n1", "order\t1", "ordér", "a/b"] {
        assert!(
            ClientOrderId::new(value).is_err(),
            "unexpectedly accepted {value:?}"
        );
        assert!(
            InstrumentId::new(value).is_err(),
            "unexpectedly accepted {value:?}"
        );
    }
}

#[test]
fn numeric_types_reject_zero() {
    assert_eq!(Quantity::new(0), Err(ValidationError::ZeroQuantity));
    assert_eq!(PriceTicks::new(0), Err(ValidationError::ZeroPrice));
}

#[test]
fn numeric_types_preserve_full_integer_precision() {
    assert_eq!(Quantity::new(u64::MAX).unwrap().lots(), u64::MAX);
    assert_eq!(PriceTicks::new(u64::MAX).unwrap().ticks(), u64::MAX);
}
