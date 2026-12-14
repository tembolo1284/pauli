use std::num::NonZeroUsize;

use pauli_core::execution::{ExecutionId, Fill};
use pauli_core::lifecycle::{OrderEvent, OrderStatus};
use pauli_core::replay::{RecordAction, ReplayError, ReplayRecord, replay};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

fn id() -> ClientOrderId {
    ClientOrderId::new("order-1").unwrap()
}

fn capacity() -> NonZeroUsize {
    NonZeroUsize::new(10).unwrap()
}

fn registration() -> ReplayRecord {
    ReplayRecord::new(
        1,
        RecordAction::Register(NewOrder::new(
            id(),
            InstrumentId::new("CRYPTO:SPOT:BTC:USD").unwrap(),
            Side::Buy,
            Quantity::new(10).unwrap(),
            OrderKind::Limit {
                price: PriceTicks::new(9_000_000).unwrap(),
            },
            TimeInForce::GoodTillCancelled,
        )),
    )
}

fn event(sequence: u64, event: OrderEvent) -> ReplayRecord {
    ReplayRecord::new(
        sequence,
        RecordAction::Event {
            client_order_id: id(),
            event,
        },
    )
}

fn execution() -> OrderEvent {
    OrderEvent::Execution(Fill::new(
        id(),
        ExecutionId::new("exec-1").unwrap(),
        Quantity::new(4).unwrap(),
        PriceTicks::new(8_999_999).unwrap(),
    ))
}

#[test]
fn empty_history_produces_empty_state() {
    assert!(replay(capacity(), &[]).unwrap().is_empty());
}

#[test]
fn replay_reconstructs_partial_fill_and_deduplicates_execution() {
    let records = vec![
        registration(),
        event(2, OrderEvent::SubmissionStarted),
        event(3, OrderEvent::Acknowledged),
        event(4, execution()),
        event(5, execution()),
    ];

    let first = replay(capacity(), &records).unwrap();
    let second = replay(capacity(), &records).unwrap();

    for manager in [&first, &second] {
        let tracked = manager.get(&id()).unwrap();

        assert_eq!(tracked.status(), OrderStatus::PartiallyFilled);
        assert_eq!(tracked.filled_lots(), 4);
        assert_eq!(tracked.execution_count(), 1);
    }
}

#[test]
fn unresolved_submission_remains_unresolved_after_replay() {
    let records = vec![
        registration(),
        event(2, OrderEvent::SubmissionStarted),
        event(3, OrderEvent::SubmissionUncertain),
    ];

    let manager = replay(capacity(), &records).unwrap();

    assert_eq!(
        manager.get(&id()).unwrap().status(),
        OrderStatus::SubmissionUnknown
    );
}

#[test]
fn missing_record_is_rejected() {
    let records = vec![registration(), event(3, OrderEvent::SubmissionStarted)];

    assert!(matches!(
        replay(capacity(), &records),
        Err(ReplayError::UnexpectedSequence {
            expected: 2,
            received: 3,
        })
    ));
}

#[test]
fn repeated_sequence_is_rejected() {
    let records = vec![registration(), registration()];

    assert!(matches!(
        replay(capacity(), &records),
        Err(ReplayError::UnexpectedSequence {
            expected: 2,
            received: 1,
        })
    ));
}

#[test]
fn invalid_lifecycle_history_reports_failing_sequence() {
    let records = vec![registration(), event(2, OrderEvent::CancelRequested)];

    assert!(matches!(
        replay(capacity(), &records),
        Err(ReplayError::Apply { sequence: 2, .. })
    ));
}

#[test]
fn event_without_registered_order_is_rejected() {
    let records = vec![event(1, OrderEvent::Acknowledged)];

    assert!(matches!(
        replay(capacity(), &records),
        Err(ReplayError::Apply { sequence: 1, .. })
    ));
}

#[test]
fn replay_preserves_late_fill_after_cancellation() {
    let records = vec![
        registration(),
        event(2, OrderEvent::SubmissionStarted),
        event(3, OrderEvent::Acknowledged),
        event(4, OrderEvent::CancelRequested),
        event(5, OrderEvent::CancelConfirmed),
        event(6, execution()),
    ];

    let manager = replay(capacity(), &records).unwrap();
    let tracked = manager.get(&id()).unwrap();

    assert_eq!(tracked.status(), OrderStatus::Cancelled);
    assert_eq!(tracked.filled_lots(), 4);
    assert_eq!(tracked.unfilled_lots(), 6);
}
