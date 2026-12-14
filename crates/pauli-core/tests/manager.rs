use std::num::NonZeroUsize;

use pauli_core::execution::{ExecutionId, Fill};
use pauli_core::lifecycle::{ApplyOutcome, OrderEvent, OrderStatus};
use pauli_core::manager::{ManagerError, OrderManager};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

fn id(value: &str) -> ClientOrderId {
    ClientOrderId::new(value).unwrap()
}

fn order(value: &str) -> NewOrder {
    NewOrder::new(
        id(value),
        InstrumentId::new("CRYPTO:SPOT:BTC:USD").unwrap(),
        Side::Buy,
        Quantity::new(10).unwrap(),
        OrderKind::Limit {
            price: PriceTicks::new(9_000_000).unwrap(),
        },
        TimeInForce::GoodTillCancelled,
    )
}

fn manager(capacity: usize) -> OrderManager {
    OrderManager::new(NonZeroUsize::new(capacity).unwrap())
}

fn acknowledge(manager: &mut OrderManager, value: &str) {
    manager
        .apply(&id(value), OrderEvent::SubmissionStarted)
        .unwrap();

    manager.apply(&id(value), OrderEvent::Acknowledged).unwrap();
}

fn fill(value: &str, execution: &str, quantity: u64) -> Fill {
    Fill::new(
        id(value),
        ExecutionId::new(execution).unwrap(),
        Quantity::new(quantity).unwrap(),
        PriceTicks::new(8_999_999).unwrap(),
    )
}

#[test]
fn registration_does_not_submit_an_order() {
    let mut manager = manager(2);

    assert!(manager.is_empty());

    manager.register(order("order-1")).unwrap();

    assert_eq!(manager.len(), 1);
    assert_eq!(
        manager.get(&id("order-1")).unwrap().status(),
        OrderStatus::Created
    );
}

#[test]
fn duplicate_registration_preserves_existing_state() {
    let mut manager = manager(2);
    manager.register(order("order-1")).unwrap();
    acknowledge(&mut manager, "order-1");

    assert!(matches!(
        manager.register(order("order-1")),
        Err(ManagerError::DuplicateOrder { .. })
    ));

    assert_eq!(manager.len(), 1);
    assert_eq!(
        manager.get(&id("order-1")).unwrap().status(),
        OrderStatus::Working
    );
}

#[test]
fn capacity_rejection_preserves_registered_orders() {
    let mut manager = manager(1);
    manager.register(order("order-1")).unwrap();

    assert_eq!(
        manager.register(order("order-2")),
        Err(ManagerError::CapacityReached { capacity: 1 })
    );

    assert_eq!(manager.len(), 1);
    assert!(manager.get(&id("order-1")).is_some());
    assert!(manager.get(&id("order-2")).is_none());
}

#[test]
fn unknown_order_event_does_not_create_state() {
    let mut manager = manager(2);

    assert!(matches!(
        manager.apply(&id("missing"), OrderEvent::Acknowledged),
        Err(ManagerError::UnknownOrder { .. })
    ));

    assert!(manager.is_empty());
}

#[test]
fn events_update_only_the_selected_order() {
    let mut manager = manager(2);
    manager.register(order("order-1")).unwrap();
    manager.register(order("order-2")).unwrap();

    acknowledge(&mut manager, "order-1");

    manager
        .apply(
            &id("order-1"),
            OrderEvent::Execution(fill("order-1", "exec-1", 3)),
        )
        .unwrap();

    let first = manager.get(&id("order-1")).unwrap();
    let second = manager.get(&id("order-2")).unwrap();

    assert_eq!(first.status(), OrderStatus::PartiallyFilled);
    assert_eq!(first.filled_lots(), 3);

    assert_eq!(second.status(), OrderStatus::Created);
    assert_eq!(second.filled_lots(), 0);
}

#[test]
fn repeated_execution_is_deduplicated_through_manager() {
    let mut manager = manager(1);
    manager.register(order("order-1")).unwrap();
    acknowledge(&mut manager, "order-1");

    let execution = fill("order-1", "exec-1", 4);

    manager
        .apply(&id("order-1"), OrderEvent::Execution(execution.clone()))
        .unwrap();

    assert_eq!(
        manager
            .apply(&id("order-1"), OrderEvent::Execution(execution),)
            .unwrap(),
        ApplyOutcome::Duplicate
    );

    let tracked = manager.get(&id("order-1")).unwrap();
    assert_eq!(tracked.filled_lots(), 4);
    assert_eq!(tracked.execution_count(), 1);
}

#[test]
fn completed_orders_remain_registered_and_consume_capacity() {
    let mut manager = manager(1);
    manager.register(order("order-1")).unwrap();
    acknowledge(&mut manager, "order-1");

    manager
        .apply(
            &id("order-1"),
            OrderEvent::Execution(fill("order-1", "exec-1", 10)),
        )
        .unwrap();

    assert_eq!(
        manager.get(&id("order-1")).unwrap().status(),
        OrderStatus::Filled
    );

    assert!(matches!(
        manager.register(order("order-1")),
        Err(ManagerError::DuplicateOrder { .. })
    ));

    assert!(matches!(
        manager.register(order("order-2")),
        Err(ManagerError::CapacityReached { .. })
    ));
}

#[test]
fn invalid_transition_does_not_change_registered_order() {
    let mut manager = manager(1);
    manager.register(order("order-1")).unwrap();

    assert!(matches!(
        manager.apply(&id("order-1"), OrderEvent::CancelRequested),
        Err(ManagerError::Lifecycle(_))
    ));

    assert_eq!(
        manager.get(&id("order-1")).unwrap().status(),
        OrderStatus::Created
    );
}

#[test]
fn misrouted_execution_cannot_update_either_order() {
    let mut manager = manager(2);
    manager.register(order("order-1")).unwrap();
    manager.register(order("order-2")).unwrap();

    acknowledge(&mut manager, "order-1");
    acknowledge(&mut manager, "order-2");

    assert!(matches!(
        manager.apply(
            &id("order-1"),
            OrderEvent::Execution(fill("order-2", "exec-1", 3)),
        ),
        Err(ManagerError::Lifecycle(_))
    ));

    for value in ["order-1", "order-2"] {
        let tracked = manager.get(&id(value)).unwrap();
        assert_eq!(tracked.filled_lots(), 0);
        assert_eq!(tracked.execution_count(), 0);
    }
}
