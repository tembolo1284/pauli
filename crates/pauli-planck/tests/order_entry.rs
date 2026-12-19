use std::num::NonZeroU64;

use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::venue::{ExecutionEnvironment, ExecutionScope, VenueId};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

use pauli_planck::{PlanckAdapter, SymbolBinding};
use pauli_submit::venue::{VenueAdapter, VenueClientOrderId, VenueError, VenueOrder, VenueProduct};

use planck_wire::{
    Message, NewOrder as WireOrder, OrderType, Side as WireSide, TimeInForce as WireTimeInForce,
};

fn nz(value: u64) -> NonZeroU64 {
    NonZeroU64::new(value).unwrap()
}

fn scope(account: &str) -> ExecutionScope {
    ExecutionScope::new(
        VenueId::Planck,
        ExecutionEnvironment::Paper,
        "planck-dev",
        account,
        "paper-portfolio",
    )
    .unwrap()
}

fn instrument(price_scale: u32) -> InstrumentSpec {
    InstrumentSpec::new(
        InstrumentId::new("PAPER:BTC:USD").unwrap(),
        "BTC-USD",
        DecimalIncrement::new(nz(1), 8).unwrap(),
        DecimalIncrement::new(nz(1), price_scale).unwrap(),
        Quantity::new(1).unwrap(),
    )
    .unwrap()
}

fn adapter() -> PlanckAdapter {
    PlanckAdapter::new(
        scope("paper-account"),
        vec![SymbolBinding::new(3, instrument(2), nz(1))],
    )
    .unwrap()
}

fn request(
    execution_scope: ExecutionScope,
    spec: InstrumentSpec,
    version: u64,
    symbol: u16,
    lots: u64,
    ticks: u64,
) -> Result<VenueOrder, VenueError> {
    let order = NewOrder::new(
        ClientOrderId::new("paper-001").unwrap(),
        spec.id().clone(),
        Side::Buy,
        Quantity::new(lots).unwrap(),
        OrderKind::Limit {
            price: PriceTicks::new(ticks).unwrap(),
        },
        TimeInForce::Day,
    );

    VenueOrder::new(
        execution_scope,
        order,
        spec,
        nz(version),
        VenueProduct::PlanckSymbol(symbol),
        VenueClientOrderId::Planck(nz(42)),
        false,
    )
}

#[test]
fn exact_wire_round_trip() {
    let request = request(scope("paper-account"), instrument(2), 1, 3, 125, 9_000_001).unwrap();

    let encoded = adapter().encode_order(&request).unwrap();

    assert_eq!(
        encoded,
        WireOrder {
            symbol_id: 3,
            side: WireSide::Buy,
            order_type: OrderType::Limit,
            client_order_id: 42,
            price: 9_000_001,
            qty: 125,
            tif: WireTimeInForce::Day,
        }
    );

    let bytes = encoded.to_bytes();

    assert_eq!(bytes.len(), 32);
    assert_eq!(WireOrder::decode(&bytes).unwrap(), encoded);
}

#[test]
fn wrong_account_is_rejected() {
    let request = request(
        scope("different-account"),
        instrument(2),
        1,
        3,
        125,
        9_000_001,
    )
    .unwrap();

    assert!(matches!(
        adapter().encode_order(&request),
        Err(VenueError::ScopeMismatch)
    ));
}

#[test]
fn different_units_are_rejected() {
    let request = request(scope("paper-account"), instrument(3), 1, 3, 125, 9_000_001).unwrap();

    assert!(matches!(
        adapter().encode_order(&request),
        Err(VenueError::MappingMismatch)
    ));
}

#[test]
fn changed_metadata_version_is_rejected() {
    let request = request(scope("paper-account"), instrument(2), 2, 3, 125, 9_000_001).unwrap();

    assert!(matches!(
        adapter().encode_order(&request),
        Err(VenueError::MappingMismatch)
    ));
}

#[test]
fn unknown_symbol_is_rejected() {
    let request = request(scope("paper-account"), instrument(2), 1, 22, 125, 9_000_001).unwrap();

    assert!(matches!(
        adapter().encode_order(&request),
        Err(VenueError::MappingMismatch)
    ));
}

#[test]
fn quantity_overflow_is_rejected() {
    let result = request(
        scope("paper-account"),
        instrument(2),
        1,
        3,
        u64::from(u32::MAX) + 1,
        100,
    )
    .and_then(|request| adapter().encode_order(&request));

    assert!(
        matches!(&result, Err(VenueError::QuantityOutOfRange)),
        "expected quantity overflow rejection, got {result:?}"
    );
}

#[test]
fn price_overflow_is_rejected() {
    let result = request(
        scope("paper-account"),
        instrument(2),
        1,
        3,
        1,
        i32::MAX as u64 + 1,
    )
    .and_then(|request| adapter().encode_order(&request));

    assert!(
        matches!(&result, Err(VenueError::PriceOutOfRange)),
        "expected price overflow rejection, got {result:?}"
    );
}

#[test]
fn duplicate_symbol_configuration_is_rejected() {
    let result = PlanckAdapter::new(
        scope("paper-account"),
        vec![
            SymbolBinding::new(3, instrument(2), nz(1)),
            SymbolBinding::new(3, instrument(2), nz(1)),
        ],
    );

    assert!(matches!(result, Err(VenueError::MappingMismatch)));
}

#[test]
fn unsupported_instructions_are_not_substituted() {
    for (kind, tif, post_only) in [
        (
            OrderKind::Limit {
                price: PriceTicks::new(100).unwrap(),
            },
            TimeInForce::GoodTillCancelled,
            false,
        ),
        (OrderKind::Market, TimeInForce::Day, false),
        (
            OrderKind::Limit {
                price: PriceTicks::new(100).unwrap(),
            },
            TimeInForce::Day,
            true,
        ),
    ] {
        let spec = instrument(2);

        let order = NewOrder::new(
            ClientOrderId::new("unsupported-001").unwrap(),
            spec.id().clone(),
            Side::Buy,
            Quantity::new(5).unwrap(),
            kind,
            tif,
        );

        let result = VenueOrder::new(
            scope("paper-account"),
            order,
            spec,
            nz(1),
            VenueProduct::PlanckSymbol(3),
            VenueClientOrderId::Planck(nz(1)),
            post_only,
        )
        .and_then(|request| adapter().encode_order(&request));

        assert!(result.is_err(), "unsupported instruction was accepted");
    }
}
