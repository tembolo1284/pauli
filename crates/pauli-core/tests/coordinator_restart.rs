use std::fs;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use pauli_core::codec::decode;
use pauli_core::coordinator::Coordinator;
use pauli_core::execution::{ExecutionId, Fill};
use pauli_core::journal::{JournalWriter, read_records};
use pauli_core::lifecycle::{ApplyOutcome, OrderEvent, OrderStatus};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        loop {
            let number = NEXT_ID.fetch_add(1, Ordering::Relaxed);

            let path = std::env::temp_dir().join(format!(
                "pauli-coordinator-restart-{}-{number}",
                std::process::id()
            ));

            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    continue;
                }
                Err(error) => panic!("cannot create test directory: {error}"),
            }
        }
    }

    fn journal(&self) -> PathBuf {
        self.0.join("journal.bin")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn capacity() -> NonZeroUsize {
    NonZeroUsize::new(10).unwrap()
}

fn id() -> ClientOrderId {
    ClientOrderId::new("order-1").unwrap()
}

fn order(name: &str) -> NewOrder {
    NewOrder::new(
        ClientOrderId::new(name).unwrap(),
        InstrumentId::new("CRYPTO:SPOT:BTC:USD").unwrap(),
        Side::Buy,
        Quantity::new(100).unwrap(),
        OrderKind::Limit {
            price: PriceTicks::new(9_000_000).unwrap(),
        },
        TimeInForce::GoodTillCancelled,
    )
}

fn fill() -> Fill {
    Fill::new(
        id(),
        ExecutionId::new("entry-1").unwrap(),
        Quantity::new(40).unwrap(),
        PriceTicks::new(8_999_999).unwrap(),
    )
}

#[test]
fn uncertain_submission_survives_restart_and_can_receive_evidence() {
    let scratch = Scratch::new();
    let path = scratch.journal();

    {
        let mut coordinator = Coordinator::create(&path, capacity()).unwrap();

        coordinator.register(order("order-1")).unwrap();
        coordinator
            .apply(&id(), OrderEvent::SubmissionStarted)
            .unwrap();
        coordinator
            .apply(&id(), OrderEvent::SubmissionUncertain)
            .unwrap();
    }

    {
        let mut coordinator = Coordinator::open_existing(&path, capacity(), 100).unwrap();

        assert_eq!(coordinator.last_sequence(), 3);
        assert_eq!(
            coordinator.get(&id()).unwrap().status(),
            OrderStatus::SubmissionUnknown
        );

        coordinator.apply(&id(), OrderEvent::Acknowledged).unwrap();
        coordinator
            .apply(&id(), OrderEvent::Execution(fill()))
            .unwrap();

        assert_eq!(coordinator.last_sequence(), 5);
        assert_eq!(coordinator.get(&id()).unwrap().filled_lots(), 40);
    }

    assert_eq!(read_records(&path, 100).unwrap().len(), 5);
}

#[test]
fn duplicate_execution_remains_deduplicated_across_restart() {
    let scratch = Scratch::new();
    let path = scratch.journal();

    {
        let mut coordinator = Coordinator::create(&path, capacity()).unwrap();

        coordinator.register(order("order-1")).unwrap();
        coordinator
            .apply(&id(), OrderEvent::SubmissionStarted)
            .unwrap();
        coordinator
            .apply(&id(), OrderEvent::Execution(fill()))
            .unwrap();
    }

    {
        let mut coordinator = Coordinator::open_existing(&path, capacity(), 100).unwrap();

        assert_eq!(
            coordinator
                .apply(&id(), OrderEvent::Execution(fill()))
                .unwrap(),
            ApplyOutcome::Duplicate
        );

        assert_eq!(coordinator.last_sequence(), 4);
        assert_eq!(coordinator.get(&id()).unwrap().filled_lots(), 40);
        assert_eq!(coordinator.get(&id()).unwrap().execution_count(), 1);
    }
}

#[test]
fn semantic_replay_error_rejects_open_and_releases_lock() {
    let scratch = Scratch::new();
    let path = scratch.journal();

    {
        let mut writer = JournalWriter::create(&path).unwrap();

        writer
            .append(&decode("P1|1|event|missing-order|acknowledged").unwrap())
            .unwrap();
    }

    let before = fs::read(&path).unwrap();

    assert!(Coordinator::open_existing(&path, capacity(), 100).is_err());
    assert_eq!(fs::read(&path).unwrap(), before);

    // A structural reader/writer can still inspect the file after
    // coordinator semantic validation releases its lock.
    assert!(JournalWriter::open_existing(&path, 100).is_ok());
}

#[test]
fn insufficient_capacity_rejects_replay_without_changing_journal() {
    let scratch = Scratch::new();
    let path = scratch.journal();

    {
        let mut coordinator = Coordinator::create(&path, capacity()).unwrap();
        coordinator.register(order("order-1")).unwrap();
        coordinator.register(order("order-2")).unwrap();
    }

    let before = fs::read(&path).unwrap();

    assert!(Coordinator::open_existing(&path, NonZeroUsize::new(1).unwrap(), 100,).is_err());

    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(Coordinator::open_existing(&path, capacity(), 100).is_ok());
}

#[test]
fn active_coordinator_excludes_another_coordinator() {
    let scratch = Scratch::new();
    let path = scratch.journal();

    let coordinator = Coordinator::create(&path, capacity()).unwrap();

    assert!(Coordinator::open_existing(&path, capacity(), 100).is_err());

    drop(coordinator);

    assert!(Coordinator::open_existing(&path, capacity(), 100).is_ok());
}
