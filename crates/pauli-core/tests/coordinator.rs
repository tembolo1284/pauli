use std::fs;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use pauli_core::coordinator::Coordinator;
use pauli_core::execution::{ExecutionId, Fill};
use pauli_core::journal::read_records;
use pauli_core::lifecycle::{ApplyOutcome, OrderEvent, OrderStatus};
use pauli_core::replay::replay;
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct Scratch {
    directory: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        loop {
            let number = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let directory = std::env::temp_dir()
                .join(format!("pauli-coordinator-{}-{number}", std::process::id()));

            match fs::create_dir(&directory) {
                Ok(()) => return Self { directory },
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    continue;
                }
                Err(error) => panic!("cannot create test directory: {error}"),
            }
        }
    }

    fn path(&self) -> PathBuf {
        self.directory.join("journal.bin")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn id() -> ClientOrderId {
    ClientOrderId::new("order-1").unwrap()
}

fn capacity() -> NonZeroUsize {
    NonZeroUsize::new(10).unwrap()
}

fn order() -> NewOrder {
    NewOrder::new(
        id(),
        InstrumentId::new("CRYPTO:SPOT:BTC:USD").unwrap(),
        Side::Buy,
        Quantity::new(10).unwrap(),
        OrderKind::Limit {
            price: PriceTicks::new(9_000_000).unwrap(),
        },
        TimeInForce::GoodTillCancelled,
    )
}

#[test]
fn committed_state_matches_disk_replay() {
    let scratch = Scratch::new();

    {
        let mut coordinator = Coordinator::create(scratch.path(), capacity()).unwrap();

        coordinator.register(order()).unwrap();
        coordinator
            .apply(&id(), OrderEvent::SubmissionStarted)
            .unwrap();
        coordinator
            .apply(&id(), OrderEvent::SubmissionUncertain)
            .unwrap();

        assert_eq!(coordinator.last_sequence(), 3);
        assert_eq!(
            coordinator.get(&id()).unwrap().status(),
            OrderStatus::SubmissionUnknown
        );
    }

    let records = read_records(scratch.path(), 100).unwrap();
    let recovered = replay(capacity(), &records).unwrap();

    assert_eq!(records.len(), 3);
    assert_eq!(
        recovered.get(&id()).unwrap().status(),
        OrderStatus::SubmissionUnknown
    );
}

#[test]
fn invalid_transition_is_not_journaled() {
    let scratch = Scratch::new();

    {
        let mut coordinator = Coordinator::create(scratch.path(), capacity()).unwrap();

        coordinator.register(order()).unwrap();

        assert!(
            coordinator
                .apply(&id(), OrderEvent::CancelRequested)
                .is_err()
        );

        assert_eq!(coordinator.last_sequence(), 1);
        assert_eq!(
            coordinator.get(&id()).unwrap().status(),
            OrderStatus::Created
        );
    }

    assert_eq!(read_records(scratch.path(), 100).unwrap().len(), 1);
}

#[test]
fn duplicate_registration_does_not_advance_sequence() {
    let scratch = Scratch::new();

    {
        let mut coordinator = Coordinator::create(scratch.path(), capacity()).unwrap();

        coordinator.register(order()).unwrap();

        assert!(coordinator.register(order()).is_err());
        assert_eq!(coordinator.last_sequence(), 1);
        assert_eq!(coordinator.len(), 1);
    }

    assert_eq!(read_records(scratch.path(), 100).unwrap().len(), 1);
}

#[test]
fn repeated_execution_is_journaled_but_not_double_counted() {
    let scratch = Scratch::new();

    {
        let mut coordinator = Coordinator::create(scratch.path(), capacity()).unwrap();

        coordinator.register(order()).unwrap();
        coordinator
            .apply(&id(), OrderEvent::SubmissionStarted)
            .unwrap();
        coordinator.apply(&id(), OrderEvent::Acknowledged).unwrap();

        let execution = Fill::new(
            id(),
            ExecutionId::new("exec-1").unwrap(),
            Quantity::new(4).unwrap(),
            PriceTicks::new(8_999_999).unwrap(),
        );

        coordinator
            .apply(&id(), OrderEvent::Execution(execution.clone()))
            .unwrap();

        assert_eq!(
            coordinator
                .apply(&id(), OrderEvent::Execution(execution))
                .unwrap(),
            ApplyOutcome::Duplicate
        );

        assert_eq!(coordinator.last_sequence(), 5);
        assert_eq!(coordinator.get(&id()).unwrap().filled_lots(), 4);
    }

    let records = read_records(scratch.path(), 100).unwrap();
    let recovered = replay(capacity(), &records).unwrap();

    assert_eq!(records.len(), 5);
    assert_eq!(recovered.get(&id()).unwrap().filled_lots(), 4);
    assert_eq!(recovered.get(&id()).unwrap().execution_count(), 1);
}

#[test]
fn capacity_failure_is_not_journaled() {
    let scratch = Scratch::new();

    {
        let mut coordinator =
            Coordinator::create(scratch.path(), NonZeroUsize::new(1).unwrap()).unwrap();

        coordinator.register(order()).unwrap();

        let another = NewOrder::new(
            ClientOrderId::new("order-2").unwrap(),
            InstrumentId::new("CRYPTO:SPOT:BTC:USD").unwrap(),
            Side::Buy,
            Quantity::new(1).unwrap(),
            OrderKind::Market,
            TimeInForce::Day,
        );

        assert!(coordinator.register(another).is_err());
        assert_eq!(coordinator.last_sequence(), 1);
    }

    assert_eq!(read_records(scratch.path(), 100).unwrap().len(), 1);
}
