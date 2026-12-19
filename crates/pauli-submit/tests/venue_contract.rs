use std::cell::Cell;
use std::collections::HashSet;
use std::num::NonZeroU64;

use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};

use pauli_core::venue::{ExecutionEnvironment, ExecutionScope, ScopedClientOrderId, VenueId};

use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

use pauli_submit::venue::{
    RecoveryProtocol, VenueAdapter, VenueCapabilities, VenueClientOrderId, VenueError, VenueOrder,
    VenueProduct, prepare_checked,
};

fn scope(venue: VenueId, environment: ExecutionEnvironment) -> ExecutionScope {
    ExecutionScope::new(venue, environment, "instance-a", "account-a", "portfolio-a").unwrap()
}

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

fn order(side: Side, tif: TimeInForce, lots: u64, ticks: u64) -> NewOrder {
    NewOrder::new(
        ClientOrderId::new("order-1").unwrap(),
        spec().id().clone(),
        side,
        Quantity::new(lots).unwrap(),
        OrderKind::Limit {
            price: PriceTicks::new(ticks).unwrap(),
        },
        tif,
    )
}

fn planck(order: NewOrder, post_only: bool) -> Result<VenueOrder, VenueError> {
    VenueOrder::new(
        scope(VenueId::Planck, ExecutionEnvironment::Paper),
        order,
        spec(),
        NonZeroU64::new(1).unwrap(),
        VenueProduct::PlanckSymbol(3),
        VenueClientOrderId::Planck(NonZeroU64::new(1).unwrap()),
        post_only,
    )
}

fn coinbase(order: NewOrder, post_only: bool) -> Result<VenueOrder, VenueError> {
    let wire_id = VenueClientOrderId::Coinbase(order.client_order_id().clone());

    VenueOrder::new(
        scope(VenueId::CoinbaseSpot, ExecutionEnvironment::Live),
        order,
        spec(),
        NonZeroU64::new(1).unwrap(),
        VenueProduct::CoinbaseSpot("BTC-USD".into()),
        wire_id,
        post_only,
    )
}

#[test]
fn scope_partitions_order_identity() {
    let venue = VenueId::Planck;
    let environment = ExecutionEnvironment::Paper;

    let scopes = [
        scope(venue, environment),
        scope(venue, ExecutionEnvironment::OfflineSimulation),
        scope(
            VenueId::CoinbaseSpot,
            ExecutionEnvironment::OfflineSimulation,
        ),
        scope(VenueId::CoinbaseSpot, ExecutionEnvironment::Live),
        ExecutionScope::new(venue, environment, "instance-b", "account-a", "portfolio-a").unwrap(),
        ExecutionScope::new(venue, environment, "instance-a", "account-b", "portfolio-a").unwrap(),
        ExecutionScope::new(venue, environment, "instance-a", "account-a", "portfolio-b").unwrap(),
    ];

    let keys: HashSet<_> = scopes
        .into_iter()
        .map(|scope| ScopedClientOrderId::new(scope, ClientOrderId::new("order-1").unwrap()))
        .collect();

    assert_eq!(keys.len(), 7);
}

#[test]
fn unsupported_venue_environment_and_bad_identity_are_rejected() {
    for (venue, environment) in [
        (VenueId::Planck, ExecutionEnvironment::Live),
        (VenueId::CoinbaseSpot, ExecutionEnvironment::Paper),
    ] {
        assert!(
            ExecutionScope::new(venue, environment, "instance", "account", "portfolio",).is_err()
        );
    }

    for invalid in ["", "bad account", "../account", "a/b"] {
        assert!(
            ExecutionScope::new(
                VenueId::Planck,
                ExecutionEnvironment::Paper,
                "instance",
                invalid,
                "portfolio",
            )
            .is_err()
        );
    }
}

#[test]
fn supported_coinbase_pilot_is_preserved() {
    let request = coinbase(
        order(Side::Buy, TimeInForce::GoodTillCancelled, 100, 10_000),
        true,
    )
    .unwrap();

    assert!(request.post_only());

    assert_eq!(request.spec_version().get(), 1);

    assert_eq!(
        request.wire_client_id(),
        &VenueClientOrderId::Coinbase(ClientOrderId::new("order-1").unwrap())
    );
}

#[test]
fn coinbase_rejects_instructions_outside_pilot() {
    for (side, tif, post_only) in [
        (Side::Sell, TimeInForce::GoodTillCancelled, true),
        (Side::Buy, TimeInForce::Day, true),
        (Side::Buy, TimeInForce::GoodTillCancelled, false),
    ] {
        assert_eq!(
            coinbase(order(side, tif, 100, 10_000,), post_only,),
            Err(VenueError::UnsupportedInstruction)
        );
    }
}

#[test]
fn planck_day_limit_supports_both_sides() {
    for side in [Side::Buy, Side::Sell] {
        let request = planck(order(side, TimeInForce::Day, 100, 10_000), false).unwrap();

        assert_eq!(request.order().side(), side);

        assert_eq!(request.product(), &VenueProduct::PlanckSymbol(3));
    }
}

#[test]
fn planck_must_not_silently_convert_gtc_or_post_only() {
    for (tif, post_only) in [
        (TimeInForce::GoodTillCancelled, false),
        (TimeInForce::Day, true),
        (TimeInForce::ImmediateOrCancel, false),
        (TimeInForce::FillOrKill, false),
    ] {
        assert_eq!(
            planck(order(Side::Buy, tif, 100, 10_000,), post_only,),
            Err(VenueError::UnsupportedInstruction)
        );
    }
}

#[test]
fn planck_checked_wire_ranges() {
    let qty = u64::from(u32::MAX);
    let price = i32::MAX as u64;

    assert!(planck(order(Side::Buy, TimeInForce::Day, qty, price,), false,).is_ok());

    assert_eq!(
        planck(order(Side::Buy, TimeInForce::Day, qty + 1, price,), false,),
        Err(VenueError::QuantityOutOfRange)
    );

    assert_eq!(
        planck(order(Side::Buy, TimeInForce::Day, qty, price + 1,), false,),
        Err(VenueError::PriceOutOfRange)
    );
}

#[test]
fn mismatched_product_and_wire_id_do_not_bind() {
    let original = order(Side::Buy, TimeInForce::GoodTillCancelled, 100, 10_000);

    for (product, id) in [
        (
            VenueProduct::CoinbaseSpot("ETH-USD".into()),
            VenueClientOrderId::Coinbase(original.client_order_id().clone()),
        ),
        (
            VenueProduct::CoinbaseSpot("BTC-USD".into()),
            VenueClientOrderId::Coinbase(ClientOrderId::new("other-order").unwrap()),
        ),
        (
            VenueProduct::PlanckSymbol(3),
            VenueClientOrderId::Planck(NonZeroU64::new(1).unwrap()),
        ),
    ] {
        assert_eq!(
            VenueOrder::new(
                scope(VenueId::CoinbaseSpot, ExecutionEnvironment::Live,),
                original.clone(),
                spec(),
                NonZeroU64::new(1).unwrap(),
                product,
                id,
                true,
            ),
            Err(VenueError::MappingMismatch)
        );
    }
}

/// Fictional pure encoder.
///
/// It counts calls but performs no transport operations.
struct FixtureEncoder {
    scope: ExecutionScope,
    calls: Cell<u32>,
}

impl VenueAdapter for FixtureEncoder {
    type EncodedOrder = u64;

    fn scope(&self) -> &ExecutionScope {
        &self.scope
    }

    fn encode_order(&self, request: &VenueOrder) -> Result<Self::EncodedOrder, VenueError> {
        self.calls.set(self.calls.get() + 1);

        Ok(request.order().quantity().lots())
    }
}

#[test]
fn scope_check_precedes_adapter_encoding() {
    let request = planck(order(Side::Buy, TimeInForce::Day, 100, 10_000), false).unwrap();

    let wrong = FixtureEncoder {
        scope: scope(VenueId::Planck, ExecutionEnvironment::OfflineSimulation),
        calls: Cell::new(0),
    };

    assert_eq!(
        prepare_checked(&wrong, &request,),
        Err(VenueError::ScopeMismatch)
    );

    assert_eq!(wrong.calls.get(), 0);

    let right = FixtureEncoder {
        scope: request.scope().clone(),
        calls: Cell::new(0),
    };

    assert_eq!(prepare_checked(&right, &request,), Ok(100));

    assert_eq!(right.calls.get(), 1);
}

#[test]
fn recovery_strategies_are_venue_specific() {
    let coinbase = VenueCapabilities::for_venue(VenueId::CoinbaseSpot);

    let planck = VenueCapabilities::for_venue(VenueId::Planck);

    assert_eq!(coinbase.recovery, RecoveryProtocol::ClientIdHistory);

    assert_eq!(planck.recovery, RecoveryProtocol::SessionReportReplay);

    assert!(coinbase.supports_post_only);
    assert!(!planck.supports_post_only);

    assert!(coinbase.supports_cancel_by_venue_id && planck.supports_cancel_by_venue_id);
}

#[test]
fn market_orders_are_outside_both_initial_profiles() {
    for (venue, tif, post_only) in [
        (VenueId::CoinbaseSpot, TimeInForce::GoodTillCancelled, true),
        (VenueId::Planck, TimeInForce::Day, false),
    ] {
        let order = NewOrder::new(
            ClientOrderId::new("market-1").unwrap(),
            spec().id().clone(),
            Side::Buy,
            Quantity::new(100).unwrap(),
            OrderKind::Market,
            tif,
        );

        let result = match venue {
            VenueId::CoinbaseSpot => coinbase(order, post_only),
            VenueId::Planck => planck(order, post_only),
        };

        assert_eq!(result, Err(VenueError::UnsupportedInstruction));
    }
}
