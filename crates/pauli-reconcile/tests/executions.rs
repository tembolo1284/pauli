use std::num::NonZeroU64;

use pauli_coinbase::history::HistoricalFill;
use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::lifecycle::{OrderEvent, OrderStatus, TrackedOrder};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};
use pauli_reconcile::build_execution_plan;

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

    let order = NewOrder::new(
        ClientOrderId::new("client-1").unwrap(),
        instrument,
        Side::Buy,
        Quantity::new(100).unwrap(),
        OrderKind::Limit {
            price: PriceTicks::new(9_000_000).unwrap(),
        },
        TimeInForce::GoodTillCancelled,
    );

    let mut tracked = TrackedOrder::new(order);
    tracked.apply(OrderEvent::SubmissionStarted).unwrap();
    tracked.apply(OrderEvent::SubmissionUncertain).unwrap();

    (spec, tracked)
}

fn fill(entry: &str, size: &str) -> HistoricalFill {
    HistoricalFill {
        entry_id: entry.to_owned(),
        trade_id: format!("trade-{entry}"),
        order_id: "venue-1".to_owned(),
        product_id: "BTC-USD".to_owned(),
        side: "BUY".to_owned(),
        price: "89999.99".to_owned(),
        size: size.to_owned(),
        size_in_quote: false,
        commission: "0.001".to_owned(),
        trade_time: "2026-12-01T12:00:00Z".to_owned(),
    }
}

#[test]
fn exact_conversion_and_preview_preserve_original_state() {
    let (spec, tracked) = setup();

    let plan = build_execution_plan(
        &spec,
        tracked.order(),
        "venue-1",
        &[fill("entry-1", "0.00000040")],
    )
    .unwrap();

    let execution = &plan.executions()[0];

    assert_eq!(execution.fill.quantity().lots(), 40);
    assert_eq!(execution.fill.price().ticks(), 8_999_999);
    assert_eq!(execution.source.commission, "0.001");

    let candidate = plan.preview(&tracked).unwrap();

    assert_eq!(candidate.status(), OrderStatus::PartiallyFilled);
    assert_eq!(candidate.filled_lots(), 40);
    assert_eq!(tracked.status(), OrderStatus::SubmissionUnknown);
    assert_eq!(tracked.filled_lots(), 0);
}

#[test]
fn repeated_reports_and_repeated_preview_do_not_double_count() {
    let (spec, tracked) = setup();
    let source = fill("entry-1", "0.00000040");

    let plan =
        build_execution_plan(&spec, tracked.order(), "venue-1", &[source.clone(), source]).unwrap();

    assert_eq!(plan.executions().len(), 1);
    assert_eq!(plan.duplicate_reports(), 1);

    let first = plan.preview(&tracked).unwrap();
    let second = plan.preview(&first).unwrap();

    assert_eq!(second.filled_lots(), 40);
    assert_eq!(second.execution_count(), 1);
}

#[test]
fn conflicting_fee_evidence_is_not_silently_discarded() {
    let (spec, tracked) = setup();
    let first = fill("entry-1", "0.00000040");
    let mut second = first.clone();
    second.commission = "0.002".to_owned();

    assert!(build_execution_plan(&spec, tracked.order(), "venue-1", &[first, second],).is_err());
}

#[test]
fn fractional_lots_and_fractional_ticks_are_rejected() {
    let (spec, tracked) = setup();

    for source in [fill("entry-1", "0.000000001"), {
        let mut source = fill("entry-1", "0.00000040");
        source.price = "89999.991".to_owned();
        source
    }] {
        assert!(build_execution_plan(&spec, tracked.order(), "venue-1", &[source],).is_err());
    }
}

#[test]
fn wrong_order_product_side_and_quote_size_are_rejected() {
    let (spec, tracked) = setup();
    let original = fill("entry-1", "0.00000040");

    let mut wrong_order = original.clone();
    wrong_order.order_id = "another-order".to_owned();

    let mut wrong_product = original.clone();
    wrong_product.product_id = "ETH-USD".to_owned();

    let mut wrong_side = original.clone();
    wrong_side.side = "SELL".to_owned();

    let mut quote_size = original;
    quote_size.size_in_quote = true;

    for source in [wrong_order, wrong_product, wrong_side, quote_size] {
        assert!(build_execution_plan(&spec, tracked.order(), "venue-1", &[source],).is_err());
    }
}

#[test]
fn execution_price_cannot_exceed_buy_limit() {
    let (spec, tracked) = setup();
    let mut source = fill("entry-1", "0.00000040");
    source.price = "90000.01".to_owned();

    assert!(build_execution_plan(&spec, tracked.order(), "venue-1", &[source],).is_err());
}

#[test]
fn source_overfill_is_rejected() {
    let (spec, tracked) = setup();

    assert!(
        build_execution_plan(
            &spec,
            tracked.order(),
            "venue-1",
            &[fill("entry-1", "0.00000060"), fill("entry-2", "0.00000050"),],
        )
        .is_err()
    );
}

#[test]
fn preview_detects_overfill_against_existing_executions() {
    let (spec, tracked) = setup();

    let first = build_execution_plan(
        &spec,
        tracked.order(),
        "venue-1",
        &[fill("entry-1", "0.00000060")],
    )
    .unwrap();

    let candidate = first.preview(&tracked).unwrap();

    let second = build_execution_plan(
        &spec,
        tracked.order(),
        "venue-1",
        &[fill("entry-2", "0.00000050")],
    )
    .unwrap();

    assert!(second.preview(&candidate).is_err());
    assert_eq!(candidate.filled_lots(), 60);
    assert_eq!(tracked.filled_lots(), 0);
}

#[test]
fn complete_execution_plan_reaches_filled_state() {
    let (spec, tracked) = setup();

    let plan = build_execution_plan(
        &spec,
        tracked.order(),
        "venue-1",
        &[fill("entry-1", "0.00000040"), fill("entry-2", "0.00000060")],
    )
    .unwrap();

    let candidate = plan.preview(&tracked).unwrap();

    assert_eq!(candidate.status(), OrderStatus::Filled);
    assert_eq!(candidate.filled_lots(), 100);
}

#[test]
fn zero_and_scientific_notation_are_rejected() {
    let (spec, tracked) = setup();

    for size in ["0", "1e-8", "-0.00000001"] {
        assert!(
            build_execution_plan(&spec, tracked.order(), "venue-1", &[fill("entry-1", size)],)
                .is_err()
        );
    }
}
