use std::fs;
use std::num::{NonZeroU16, NonZeroU64};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::lifecycle::OrderStatus;
use pauli_core::venue::{ExecutionEnvironment, ExecutionScope, ScopedClientOrderId, VenueId};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

use pauli_planck::{
    ClientIds, OrderRegistry, PlanckAdapter, PlanckError, ReconciledBook, ReportCheckpoint,
    ReportCursor, ReportJournal, SymbolBinding,
};

use pauli_submit::venue::{VenueClientOrderId, VenueOrder, VenueProduct};

use planck_wire::{
    CancelReason, Canceled, Executed, Liquidity, LoginAccepted, OrderAccepted, VenueMessage,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();

        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);

        let path = std::env::temp_dir().join(format!(
            "pauli-combined-recovery-{}-{now}-{counter}",
            std::process::id(),
        ));

        fs::create_dir(&path).unwrap();

        Self(path)
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn scope() -> ExecutionScope {
    ExecutionScope::new(
        VenueId::Planck,
        ExecutionEnvironment::OfflineSimulation,
        "combined-recovery",
        "account",
        "portfolio",
    )
    .unwrap()
}

fn client_id() -> NonZeroU16 {
    NonZeroU16::new(7).unwrap()
}

fn prepare(directory: &Directory) {
    let mut ids =
        ClientIds::create(&directory.0.join("ids.journal"), scope(), client_id()).unwrap();

    let mut cursor = ReportCursor::from_login(
        &ids,
        None,
        LoginAccepted {
            session_id: 7,
            idle_timeout_ms: 3000,
            epoch: 100,
            next_report: 1,
            live_from: 1,
            last_client_order_id: 0,
            venue: planck_wire::VenueId {
                history_high: 1,
                history_low: 2,
                generation: 1,
            },
        },
    )
    .unwrap();

    let mut reports = ReportJournal::create(
        &directory.0.join("reports.journal"),
        &ids,
        cursor.checkpoint(),
    )
    .unwrap();

    let mut registry =
        OrderRegistry::create(&directory.0.join("orders.journal"), &ids, &reports).unwrap();

    let spec = InstrumentSpec::new(
        InstrumentId::new("PAPER:BTC:USD").unwrap(),
        "BTC-USD",
        DecimalIncrement::new(NonZeroU64::MIN, 8).unwrap(),
        DecimalIncrement::new(NonZeroU64::MIN, 2).unwrap(),
        Quantity::new(1).unwrap(),
    )
    .unwrap();

    let adapter = PlanckAdapter::new(
        scope(),
        vec![SymbolBinding::new(3, spec.clone(), NonZeroU64::MIN)],
    )
    .unwrap();

    let internal_id = ClientOrderId::new("recovery-001").unwrap();

    let key = ScopedClientOrderId::new(scope(), internal_id.clone());

    let wire_id = ids.allocate(&key).unwrap();

    let request = VenueOrder::new(
        scope(),
        NewOrder::new(
            internal_id,
            spec.id().clone(),
            Side::Buy,
            Quantity::new(10).unwrap(),
            OrderKind::Limit {
                price: PriceTicks::new(10_004).unwrap(),
            },
            TimeInForce::Day,
        ),
        spec,
        NonZeroU64::MIN,
        VenueProduct::PlanckSymbol(3),
        VenueClientOrderId::Planck(wire_id),
        false,
    )
    .unwrap();

    registry
        .register(&ids, &reports, &adapter, &request)
        .unwrap();

    let messages = [
        VenueMessage::OrderAccepted(OrderAccepted {
            client_order_id: wire_id.get(),
            order_id: 55,
            timestamp: 1000,
        }),
        VenueMessage::Executed(Executed {
            liquidity: Liquidity::Maker,
            order_id: 55,
            match_id: 99,
            price: 10_004,
            qty: 4,
            leaves: 6,
            timestamp: 2000,
        }),
        VenueMessage::Canceled(Canceled {
            reason: CancelReason::UserRequested,
            order_id: 55,
            qty: 6,
            timestamp: 3000,
        }),
    ];

    for message in messages {
        cursor
            .observe(message, |current, report, next| {
                reports.append(current, report, next)
            })
            .unwrap();
    }

    let book = ReconciledBook::rebuild(&registry, &reports).unwrap();

    let order = book.get(wire_id.get()).unwrap();

    assert_eq!(order.status(), OrderStatus::Cancelled);
    assert_eq!(order.filled_lots(), 4);
    assert_eq!(order.cancelled_lots(), 6);
}

#[test]
fn all_three_journals_recover_identical_order_state() {
    let directory = Directory::new();

    prepare(&directory);

    let ids = ClientIds::recover(&directory.0.join("ids.journal"), scope(), client_id()).unwrap();

    let reports = ReportJournal::recover(&directory.0.join("reports.journal"), &ids).unwrap();

    let registry =
        OrderRegistry::recover(&directory.0.join("orders.journal"), &ids, &reports).unwrap();

    let book = ReconciledBook::rebuild(&registry, &reports).unwrap();

    let order = book.by_venue_order_id(55).unwrap();

    assert_eq!(
        order.binding().order().client_order_id().as_str(),
        "recovery-001"
    );

    assert_eq!(order.binding().wire().qty, 10);
    assert_eq!(order.binding().wire().price, 10_004);
    assert_eq!(order.status(), OrderStatus::Cancelled);
    assert_eq!(order.filled_lots(), 4);
    assert_eq!(order.cancelled_lots(), 6);
    assert_eq!(order.open_lots(), Some(0));
    assert_eq!(order.execution_count(), 1);

    assert_eq!(book.checkpoint().next_report().get(), 4);
}

#[test]
fn registration_recovery_rejects_different_epoch() {
    let directory = Directory::new();

    prepare(&directory);

    let ids = ClientIds::recover(&directory.0.join("ids.journal"), scope(), client_id()).unwrap();

    let checkpoint = ReportCheckpoint::new(
        scope(),
        client_id(),
        NonZeroU64::new(101).unwrap(),
        NonZeroU64::MIN,
    )
    .unwrap();

    let other_reports = ReportJournal::create(
        &directory.0.join("other-reports.journal"),
        &ids,
        &checkpoint,
    )
    .unwrap();

    assert!(matches!(
        OrderRegistry::recover(&directory.0.join("orders.journal"), &ids, &other_reports,),
        Err(PlanckError::IdentityMismatch)
    ));
}

#[test]
fn missing_allocations_block_registration_recovery() {
    let directory = Directory::new();

    prepare(&directory);

    let empty_ids =
        ClientIds::create(&directory.0.join("empty-ids.journal"), scope(), client_id()).unwrap();

    let reports = ReportJournal::recover(&directory.0.join("reports.journal"), &empty_ids).unwrap();

    assert!(
        OrderRegistry::recover(&directory.0.join("orders.journal"), &empty_ids, &reports,).is_err()
    );
}

#[test]
fn new_registry_cannot_replace_missing_historical_registry() {
    let directory = Directory::new();

    prepare(&directory);

    let ids = ClientIds::recover(&directory.0.join("ids.journal"), scope(), client_id()).unwrap();

    let reports = ReportJournal::recover(&directory.0.join("reports.journal"), &ids).unwrap();

    let replacement = directory.0.join("replacement-orders.journal");

    assert!(OrderRegistry::create(&replacement, &ids, &reports,).is_err());

    assert!(!replacement.exists());
}

#[test]
fn repeated_reconstruction_is_deterministic() {
    let directory = Directory::new();

    prepare(&directory);

    let ids = ClientIds::recover(&directory.0.join("ids.journal"), scope(), client_id()).unwrap();

    let reports = ReportJournal::recover(&directory.0.join("reports.journal"), &ids).unwrap();

    let registry =
        OrderRegistry::recover(&directory.0.join("orders.journal"), &ids, &reports).unwrap();

    let first = ReconciledBook::rebuild(&registry, &reports).unwrap();

    let second = ReconciledBook::rebuild(&registry, &reports).unwrap();

    let first_order = first.get(1).unwrap();
    let second_order = second.get(1).unwrap();

    assert_eq!(first.checkpoint(), second.checkpoint());

    assert_eq!(first_order.binding(), second_order.binding());

    assert_eq!(first_order.status(), second_order.status());

    assert_eq!(first_order.executions(), second_order.executions());

    assert_eq!(first_order.filled_lots(), second_order.filled_lots());

    assert_eq!(first_order.cancelled_lots(), second_order.cancelled_lots());
}
