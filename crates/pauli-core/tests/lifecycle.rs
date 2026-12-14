use pauli_core::execution::{ExecutionId, Fill};
use pauli_core::lifecycle::{ApplyOutcome, LifecycleError, OrderEvent, OrderStatus, TrackedOrder};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

fn order(quantity: u64) -> TrackedOrder {
    TrackedOrder::new(NewOrder::new(
        ClientOrderId::new("order-1").unwrap(),
        InstrumentId::new("US:ETF:SPY").unwrap(),
        Side::Buy,
        Quantity::new(quantity).unwrap(),
        OrderKind::Limit {
            price: PriceTicks::new(50_000).unwrap(),
        },
        TimeInForce::Day,
    ))
}

fn fill(id: &str, quantity: u64) -> Fill {
    Fill::new(
        ClientOrderId::new("order-1").unwrap(),
        ExecutionId::new(id).unwrap(),
        Quantity::new(quantity).unwrap(),
        PriceTicks::new(49_999).unwrap(),
    )
}

fn working(quantity: u64) -> TrackedOrder {
    let mut tracked = order(quantity);
    tracked.apply(OrderEvent::SubmissionStarted).unwrap();
    tracked.apply(OrderEvent::Acknowledged).unwrap();
    tracked
}

#[test]
fn partial_then_complete_execution() {
    let mut tracked = working(10);

    tracked
        .apply(OrderEvent::Execution(fill("exec-1", 4)))
        .unwrap();

    assert_eq!(tracked.status(), OrderStatus::PartiallyFilled);
    assert_eq!(tracked.filled_lots(), 4);
    assert_eq!(tracked.unfilled_lots(), 6);

    tracked
        .apply(OrderEvent::Execution(fill("exec-2", 6)))
        .unwrap();

    assert_eq!(tracked.status(), OrderStatus::Filled);
    assert_eq!(tracked.filled_lots(), 10);
    assert_eq!(tracked.unfilled_lots(), 0);
    assert_eq!(tracked.execution_count(), 2);
}

#[test]
fn submission_timeout_requires_resolution_and_blocks_resubmission() {
    let mut tracked = order(10);
    tracked.apply(OrderEvent::SubmissionStarted).unwrap();
    tracked.apply(OrderEvent::SubmissionUncertain).unwrap();

    assert_eq!(tracked.status(), OrderStatus::SubmissionUnknown);

    assert!(matches!(
        tracked.apply(OrderEvent::SubmissionStarted),
        Err(LifecycleError::InvalidTransition { .. })
    ));

    tracked.apply(OrderEvent::Acknowledged).unwrap();
    assert_eq!(tracked.status(), OrderStatus::Working);
}

#[test]
fn execution_can_resolve_an_uncertain_submission_before_ack() {
    let mut tracked = order(10);
    tracked.apply(OrderEvent::SubmissionStarted).unwrap();
    tracked.apply(OrderEvent::SubmissionUncertain).unwrap();

    tracked
        .apply(OrderEvent::Execution(fill("exec-1", 3)))
        .unwrap();

    assert_eq!(tracked.status(), OrderStatus::PartiallyFilled);

    tracked.apply(OrderEvent::Acknowledged).unwrap();

    assert_eq!(tracked.status(), OrderStatus::PartiallyFilled);
    assert_eq!(tracked.filled_lots(), 3);
}

#[test]
fn repeated_execution_is_counted_once_even_after_full_fill() {
    let mut tracked = working(10);
    let execution = fill("exec-1", 10);

    assert_eq!(
        tracked
            .apply(OrderEvent::Execution(execution.clone()))
            .unwrap(),
        ApplyOutcome::Applied
    );

    assert_eq!(
        tracked.apply(OrderEvent::Execution(execution)).unwrap(),
        ApplyOutcome::Duplicate
    );

    assert_eq!(tracked.status(), OrderStatus::Filled);
    assert_eq!(tracked.filled_lots(), 10);
    assert_eq!(tracked.execution_count(), 1);
}

#[test]
fn conflicting_execution_id_is_rejected_without_mutation() {
    let mut tracked = working(10);

    tracked
        .apply(OrderEvent::Execution(fill("exec-1", 3)))
        .unwrap();

    assert!(matches!(
        tracked.apply(OrderEvent::Execution(fill("exec-1", 4))),
        Err(LifecycleError::ConflictingExecution { .. })
    ));

    assert_eq!(tracked.status(), OrderStatus::PartiallyFilled);
    assert_eq!(tracked.filled_lots(), 3);
    assert_eq!(tracked.execution_count(), 1);
}

#[test]
fn overfill_is_rejected_without_recording_execution() {
    let mut tracked = working(10);

    tracked
        .apply(OrderEvent::Execution(fill("exec-1", 7)))
        .unwrap();

    assert_eq!(
        tracked.apply(OrderEvent::Execution(fill("exec-2", 4))),
        Err(LifecycleError::Overfill {
            remaining: 3,
            received: 4,
        })
    );

    assert_eq!(tracked.filled_lots(), 7);
    assert_eq!(tracked.execution_count(), 1);
}

#[test]
fn cancellation_preserves_fills_and_accepts_late_execution() {
    let mut tracked = working(10);

    tracked
        .apply(OrderEvent::Execution(fill("exec-1", 3)))
        .unwrap();

    tracked.apply(OrderEvent::CancelRequested).unwrap();
    tracked.apply(OrderEvent::CancelConfirmed).unwrap();

    assert_eq!(tracked.status(), OrderStatus::Cancelled);

    tracked
        .apply(OrderEvent::Execution(fill("exec-2", 2)))
        .unwrap();

    assert_eq!(tracked.status(), OrderStatus::Cancelled);
    assert_eq!(tracked.filled_lots(), 5);
    assert_eq!(tracked.unfilled_lots(), 5);
}

#[test]
fn complete_fill_wins_cancel_race() {
    let mut tracked = working(10);
    tracked.apply(OrderEvent::CancelRequested).unwrap();

    tracked
        .apply(OrderEvent::Execution(fill("exec-1", 10)))
        .unwrap();

    tracked.apply(OrderEvent::CancelConfirmed).unwrap();

    assert_eq!(tracked.status(), OrderStatus::Filled);
    assert_eq!(tracked.filled_lots(), 10);
}

#[test]
fn cancel_rejection_restores_partial_fill_status() {
    let mut tracked = working(10);
    tracked.apply(OrderEvent::CancelRequested).unwrap();

    tracked
        .apply(OrderEvent::Execution(fill("exec-1", 2)))
        .unwrap();

    assert_eq!(tracked.status(), OrderStatus::PendingCancel);

    tracked.apply(OrderEvent::CancelRejected).unwrap();

    assert_eq!(tracked.status(), OrderStatus::PartiallyFilled);
    assert_eq!(tracked.filled_lots(), 2);
}

#[test]
fn destination_can_cancel_without_a_local_cancel_request() {
    let mut tracked = working(10);
    tracked.apply(OrderEvent::CancelConfirmed).unwrap();

    assert_eq!(tracked.status(), OrderStatus::Cancelled);
}

#[test]
fn rejected_order_cannot_be_resubmitted_or_filled() {
    let mut tracked = order(10);
    tracked.apply(OrderEvent::SubmissionStarted).unwrap();
    tracked.apply(OrderEvent::Rejected).unwrap();

    assert!(tracked.apply(OrderEvent::SubmissionStarted).is_err());
    assert!(
        tracked
            .apply(OrderEvent::Execution(fill("exec-1", 1)))
            .is_err()
    );

    assert_eq!(tracked.status(), OrderStatus::Rejected);
    assert_eq!(tracked.filled_lots(), 0);
}

#[test]
fn execution_for_another_order_is_rejected() {
    let mut tracked = working(10);

    let execution = Fill::new(
        ClientOrderId::new("order-2").unwrap(),
        ExecutionId::new("exec-1").unwrap(),
        Quantity::new(1).unwrap(),
        PriceTicks::new(49_999).unwrap(),
    );

    assert_eq!(
        tracked.apply(OrderEvent::Execution(execution)),
        Err(LifecycleError::WrongOrder)
    );

    assert_eq!(tracked.status(), OrderStatus::Working);
    assert_eq!(tracked.execution_count(), 0);
}

#[test]
fn maximum_quantity_does_not_overflow() {
    let mut tracked = working(u64::MAX);

    tracked
        .apply(OrderEvent::Execution(fill("exec-1", u64::MAX - 1)))
        .unwrap();

    assert_eq!(
        tracked.apply(OrderEvent::Execution(fill("exec-2", 2))),
        Err(LifecycleError::Overfill {
            remaining: 1,
            received: 2,
        })
    );

    tracked
        .apply(OrderEvent::Execution(fill("exec-3", 1)))
        .unwrap();

    assert_eq!(tracked.status(), OrderStatus::Filled);
    assert_eq!(tracked.filled_lots(), u64::MAX);
}
