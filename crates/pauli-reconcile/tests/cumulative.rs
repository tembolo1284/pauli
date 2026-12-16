use std::num::NonZeroU64;

use pauli_coinbase::history::{HistoricalFill, HistoricalOrder};
use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::lifecycle::{OrderEvent, TrackedOrder};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};
use pauli_reconcile::build_execution_plan;
use pauli_reconcile::cumulative::{QuantityAgreement, StatusAgreement, check_cumulative};

fn setup() -> (InstrumentSpec, TrackedOrder) {
    let instrument = InstrumentId::new("CRYPTO:SPOT:BTC:USD").unwrap();

    let spec = InstrumentSpec::new(
        instrument.clone(),
        "BTC-USD",
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 8).unwrap(),
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 2).unwrap(),
        Quantity::new(1).unwrap(),
    )
    .unwrap();

    let mut tracked = TrackedOrder::new(NewOrder::new(
        ClientOrderId::new("client-1").unwrap(),
        instrument,
        Side::Buy,
        Quantity::new(100).unwrap(),
        OrderKind::Limit {
            price: PriceTicks::new(9_000_000).unwrap(),
        },
        TimeInForce::GoodTillCancelled,
    ));

    tracked.apply(OrderEvent::SubmissionStarted).unwrap();
    tracked.apply(OrderEvent::SubmissionUncertain).unwrap();

    (spec, tracked)
}

fn fill(size: &str) -> HistoricalFill {
    HistoricalFill {
        entry_id: "entry-1".to_owned(),
        trade_id: "trade-1".to_owned(),
        order_id: "venue-1".to_owned(),
        product_id: "BTC-USD".to_owned(),
        side: "BUY".to_owned(),
        price: "89999.99".to_owned(),
        size: size.to_owned(),
        size_in_quote: false,
        commission: "0".to_owned(),
        trade_time: "2026-12-01T12:00:00Z".to_owned(),
    }
}

fn report(status: &str, filled_size: &str) -> HistoricalOrder {
    HistoricalOrder {
        order_id: "venue-1".to_owned(),
        client_order_id: "client-1".to_owned(),
        product_id: "BTC-USD".to_owned(),
        side: "BUY".to_owned(),
        status: status.to_owned(),
        filled_size: filled_size.to_owned(),
    }
}

#[test]
fn complete_execution_total_matches_filled_report() {
    let (spec, tracked) = setup();
    let plan =
        build_execution_plan(&spec, tracked.order(), "venue-1", &[fill("0.00000100")]).unwrap();

    let result = check_cumulative(&spec, &plan, &tracked, &report("FILLED", "0.00000100")).unwrap();

    assert!(result.is_consistent());
    assert_eq!(tracked.filled_lots(), 0);
}

#[test]
fn missing_executions_are_quantified() {
    let (spec, tracked) = setup();
    let plan =
        build_execution_plan(&spec, tracked.order(), "venue-1", &[fill("0.00000040")]).unwrap();

    let result = check_cumulative(&spec, &plan, &tracked, &report("FILLED", "0.00000100")).unwrap();

    assert_eq!(
        result.quantity,
        QuantityAgreement::MissingExecutions { lots: 60 }
    );
    assert!(!result.is_consistent());
}

#[test]
fn local_ahead_is_not_treated_as_success() {
    let (spec, tracked) = setup();
    let plan =
        build_execution_plan(&spec, tracked.order(), "venue-1", &[fill("0.00000100")]).unwrap();

    let result = check_cumulative(&spec, &plan, &tracked, &report("OPEN", "0.00000090")).unwrap();

    assert_eq!(result.quantity, QuantityAgreement::LocalAhead { lots: 10 });
    assert!(!result.is_consistent());
}

#[test]
fn filled_status_with_short_quantity_is_a_conflict() {
    let (spec, tracked) = setup();
    let plan =
        build_execution_plan(&spec, tracked.order(), "venue-1", &[fill("0.00000090")]).unwrap();

    let result = check_cumulative(&spec, &plan, &tracked, &report("FILLED", "0.00000090")).unwrap();

    assert_eq!(result.quantity, QuantityAgreement::Equal);
    assert_eq!(result.status, StatusAgreement::Conflict);
    assert!(!result.is_consistent());
}

#[test]
fn zero_total_is_valid_but_pending_status_stays_unresolved() {
    let (spec, tracked) = setup();
    let plan = build_execution_plan(&spec, tracked.order(), "venue-1", &[]).unwrap();

    let result =
        check_cumulative(&spec, &plan, &tracked, &report("PENDING", "0.00000000")).unwrap();

    assert_eq!(result.quantity, QuantityAgreement::Equal);
    assert_eq!(result.status, StatusAgreement::Unresolved);
    assert!(!result.is_consistent());
}

#[test]
fn invalid_or_excessive_cumulative_quantities_are_rejected() {
    let (spec, tracked) = setup();
    let plan = build_execution_plan(&spec, tracked.order(), "venue-1", &[]).unwrap();

    for value in ["-1", "1e-8", ".", "0.", "0.000000001", "0.00000101"] {
        assert!(
            check_cumulative(&spec, &plan, &tracked, &report("OPEN", value),).is_err(),
            "unexpectedly accepted {value}"
        );
    }
}

#[test]
fn destination_binding_mismatch_is_rejected() {
    let (spec, tracked) = setup();
    let plan = build_execution_plan(&spec, tracked.order(), "venue-1", &[]).unwrap();

    let mut destination = report("OPEN", "0");
    destination.order_id = "venue-2".to_owned();

    assert!(check_cumulative(&spec, &plan, &tracked, &destination).is_err());
}

#[test]
fn previously_recovered_execution_is_not_counted_twice() {
    let (spec, tracked) = setup();
    let plan =
        build_execution_plan(&spec, tracked.order(), "venue-1", &[fill("0.00000040")]).unwrap();

    let recovered = plan.preview(&tracked).unwrap();

    let result = check_cumulative(&spec, &plan, &recovered, &report("OPEN", "0.00000040")).unwrap();

    assert_eq!(result.recovered_lots, 40);
    assert!(result.is_consistent());
}
