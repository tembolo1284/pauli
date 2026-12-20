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
    ReportJournal, SymbolBinding,
};

use pauli_submit::venue::{VenueClientOrderId, VenueOrder, VenueProduct};

use planck_wire::{
    CancelReason, CancelRejected, Canceled, Executed, Liquidity, OrderAccepted, OrderRejected,
    RejectCode, VenueMessage,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct Scenario {
    directory: PathBuf,
    ids: ClientIds,
    reports: ReportJournal,
    registry: OrderRegistry,
    adapter: PlanckAdapter,
    spec: InstrumentSpec,
}

impl Scenario {
    fn new() -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();

        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);

        let directory = std::env::temp_dir().join(format!(
            "pauli-order-state-{}-{now}-{counter}",
            std::process::id(),
        ));

        fs::create_dir(&directory).unwrap();

        let scope = ExecutionScope::new(
            VenueId::Planck,
            ExecutionEnvironment::OfflineSimulation,
            "order-state-test",
            "account",
            "portfolio",
        )
        .unwrap();

        let client_id = NonZeroU16::new(7).unwrap();

        let ids =
            ClientIds::create(&directory.join("ids.journal"), scope.clone(), client_id).unwrap();

        let checkpoint = ReportCheckpoint::new(
            scope.clone(),
            client_id,
            NonZeroU64::new(100).unwrap(),
            NonZeroU64::MIN,
        )
        .unwrap();

        let reports =
            ReportJournal::create(&directory.join("reports.journal"), &ids, &checkpoint).unwrap();

        let registry =
            OrderRegistry::create(&directory.join("orders.journal"), &ids, &reports).unwrap();

        let spec = InstrumentSpec::new(
            InstrumentId::new("PAPER:BTC:USD").unwrap(),
            "BTC-USD",
            DecimalIncrement::new(NonZeroU64::MIN, 8).unwrap(),
            DecimalIncrement::new(NonZeroU64::MIN, 2).unwrap(),
            Quantity::new(1).unwrap(),
        )
        .unwrap();

        let adapter = PlanckAdapter::new(
            scope,
            vec![SymbolBinding::new(3, spec.clone(), NonZeroU64::MIN)],
        )
        .unwrap();

        Self {
            directory,
            ids,
            reports,
            registry,
            adapter,
            spec,
        }
    }

    fn register(&mut self, internal_id: &str, side: Side) -> u64 {
        let internal_id = ClientOrderId::new(internal_id).unwrap();

        let key = ScopedClientOrderId::new(self.ids.scope().clone(), internal_id.clone());

        let wire_id = self.ids.allocate(&key).unwrap();

        let order = NewOrder::new(
            internal_id,
            self.spec.id().clone(),
            side,
            Quantity::new(10).unwrap(),
            OrderKind::Limit {
                price: PriceTicks::new(10_004).unwrap(),
            },
            TimeInForce::Day,
        );

        let request = VenueOrder::new(
            self.ids.scope().clone(),
            order,
            self.spec.clone(),
            NonZeroU64::MIN,
            VenueProduct::PlanckSymbol(3),
            VenueClientOrderId::Planck(wire_id),
            false,
        )
        .unwrap();

        self.registry
            .register(&self.ids, &self.reports, &self.adapter, &request)
            .unwrap()
    }

    fn record(&mut self, message: VenueMessage) {
        let current = self.reports.checkpoint().clone();

        let next = ReportCheckpoint::new(
            current.scope().clone(),
            current.client_id(),
            current.epoch(),
            NonZeroU64::new(current.next_report().get() + 1).unwrap(),
        )
        .unwrap();

        self.reports.append(&current, &message, &next).unwrap();
    }

    fn book(&self) -> Result<ReconciledBook, PlanckError> {
        ReconciledBook::rebuild(&self.registry, &self.reports)
    }

    fn working() -> Self {
        let mut scenario = Self::new();

        let id = scenario.register("order-001", Side::Buy);

        scenario.record(accepted(id, 55));

        scenario
    }
}

impl Drop for Scenario {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn accepted(client_id: u64, venue_id: u64) -> VenueMessage {
    VenueMessage::OrderAccepted(OrderAccepted {
        client_order_id: client_id,
        order_id: venue_id,
        timestamp: 1000,
    })
}

fn executed(match_id: u64, price: i32, qty: u32, leaves: u32) -> VenueMessage {
    VenueMessage::Executed(Executed {
        liquidity: Liquidity::Maker,
        order_id: 55,
        match_id,
        price,
        qty,
        leaves,
        timestamp: 2000,
    })
}

fn canceled(qty: u32) -> VenueMessage {
    VenueMessage::Canceled(Canceled {
        reason: CancelReason::UserRequested,
        order_id: 55,
        qty,
        timestamp: 3000,
    })
}

#[test]
fn registration_does_not_establish_venue_disposition() {
    let mut scenario = Scenario::new();

    let id = scenario.register("order-001", Side::Buy);

    let book = scenario.book().unwrap();
    let order = book.get(id).unwrap();

    assert_eq!(order.status(), OrderStatus::Created);
    assert_eq!(order.open_lots(), None);
    assert_eq!(order.venue_order_id(), None);
}

#[test]
fn acceptance_binds_venue_order_id() {
    let scenario = Scenario::working();

    let book = scenario.book().unwrap();

    let order = book.by_venue_order_id(55).unwrap();

    assert_eq!(order.status(), OrderStatus::Working);
    assert_eq!(order.open_lots(), Some(10));
    assert_eq!(order.filled_lots(), 0);
}

#[test]
fn rejection_is_terminal_without_execution() {
    let mut scenario = Scenario::new();

    let id = scenario.register("order-001", Side::Buy);

    scenario.record(VenueMessage::OrderRejected(OrderRejected {
        reason: RejectCode::PriceOutOfBand,
        client_order_id: id,
    }));

    let book = scenario.book().unwrap();
    let order = book.get(id).unwrap();

    assert_eq!(order.status(), OrderStatus::Rejected);
    assert_eq!(order.open_lots(), Some(0));
    assert_eq!(order.execution_count(), 0);
}

#[test]
fn partial_fill_and_cancellation_reconcile() {
    let mut scenario = Scenario::working();

    scenario.record(executed(99, 10_004, 4, 6));

    {
        let book = scenario.book().unwrap();

        let order = book.get(1).unwrap();

        assert_eq!(order.status(), OrderStatus::PartiallyFilled);

        assert_eq!(order.open_lots(), Some(6));
    }

    scenario.record(canceled(6));

    let book = scenario.book().unwrap();
    let order = book.get(1).unwrap();

    assert_eq!(order.status(), OrderStatus::Cancelled);
    assert_eq!(order.filled_lots(), 4);
    assert_eq!(order.cancelled_lots(), 6);
    assert_eq!(order.open_lots(), Some(0));
    assert_eq!(order.execution_count(), 1);
}

#[test]
fn complete_execution_reaches_filled_state() {
    let mut scenario = Scenario::working();

    scenario.record(executed(99, 10_004, 4, 6));
    scenario.record(executed(100, 10_003, 6, 0));

    let book = scenario.book().unwrap();
    let order = book.get(1).unwrap();

    assert_eq!(order.status(), OrderStatus::Filled);
    assert_eq!(order.filled_lots(), 10);
    assert_eq!(order.open_lots(), Some(0));
    assert_eq!(order.execution_count(), 2);
}

#[test]
fn identical_execution_is_not_counted_twice() {
    let mut scenario = Scenario::working();

    let fill = executed(99, 10_004, 4, 6);

    scenario.record(fill);
    scenario.record(fill);
    scenario.record(canceled(6));

    let book = scenario.book().unwrap();
    let order = book.get(1).unwrap();

    assert_eq!(order.filled_lots(), 4);
    assert_eq!(order.execution_count(), 1);
    assert_eq!(order.tracked().execution_count(), 1);
    assert_eq!(scenario.reports.reports().len(), 4);
}

#[test]
fn conflicting_match_id_blocks_reconciliation() {
    let mut scenario = Scenario::working();

    scenario.record(executed(99, 10_004, 4, 6));
    scenario.record(executed(99, 10_003, 4, 6));

    assert!(matches!(
        scenario.book(),
        Err(PlanckError::ReportConflict { sequence: 3, .. })
    ));

    assert_eq!(scenario.reports.reports().len(), 3);
}

#[test]
fn inconsistent_leaves_quantity_is_rejected() {
    let mut scenario = Scenario::working();

    scenario.record(executed(99, 10_004, 4, 5));

    assert!(scenario.book().is_err());
}

#[test]
fn overfill_is_rejected() {
    let mut scenario = Scenario::working();

    scenario.record(executed(99, 10_004, 11, 0));

    assert!(scenario.book().is_err());
}

#[test]
fn execution_above_buy_limit_is_rejected() {
    let mut scenario = Scenario::working();

    scenario.record(executed(99, 10_005, 4, 6));

    assert!(scenario.book().is_err());
}

#[test]
fn execution_below_sell_limit_is_rejected() {
    let mut scenario = Scenario::new();

    let id = scenario.register("sell-001", Side::Sell);

    scenario.record(accepted(id, 55));
    scenario.record(executed(99, 10_003, 4, 6));

    assert!(scenario.book().is_err());
}

#[test]
fn inconsistent_cancel_quantity_is_rejected() {
    let mut scenario = Scenario::working();

    scenario.record(executed(99, 10_004, 4, 6));
    scenario.record(canceled(5));

    assert!(scenario.book().is_err());
}

#[test]
fn new_execution_after_terminal_cancel_is_rejected() {
    let mut scenario = Scenario::working();

    scenario.record(canceled(10));
    scenario.record(executed(99, 10_004, 1, 9));

    assert!(scenario.book().is_err());
}

#[test]
fn cancellation_rejection_does_not_cancel_order() {
    let mut scenario = Scenario::working();

    scenario.record(VenueMessage::CancelRejected(CancelRejected {
        reason: RejectCode::UnknownOrder,
        order_id: 55,
    }));

    let book = scenario.book().unwrap();
    let order = book.get(1).unwrap();

    assert_eq!(order.status(), OrderStatus::Working);
    assert_eq!(order.open_lots(), Some(10));
    assert_eq!(order.cancel_rejection_count(), 1);
}

#[test]
fn foreign_client_order_is_rejected() {
    let mut scenario = Scenario::new();

    scenario.record(accepted(999, 55));

    assert!(matches!(
        scenario.book(),
        Err(PlanckError::ReportConflict { sequence: 1, .. })
    ));
}

#[test]
fn venue_order_id_cannot_bind_two_client_orders() {
    let mut scenario = Scenario::working();

    let second = scenario.register("order-002", Side::Buy);

    scenario.record(accepted(second, 55));

    assert!(scenario.book().is_err());
}

#[test]
fn late_registration_cannot_explain_earlier_report() {
    let mut scenario = Scenario::new();

    scenario.record(accepted(1, 55));

    scenario.register("order-001", Side::Buy);

    assert!(matches!(
        scenario.book(),
        Err(PlanckError::ReportConflict { sequence: 1, .. })
    ));
}

#[test]
fn execution_without_accepted_order_is_rejected() {
    let mut scenario = Scenario::new();

    scenario.register("order-001", Side::Buy);

    scenario.record(executed(99, 10_004, 4, 6));

    assert!(scenario.book().is_err());
}
