use std::error::Error;
use std::fs;
use std::num::{NonZeroU16, NonZeroU64};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::lifecycle::OrderStatus;
use pauli_core::venue::{ExecutionEnvironment, ExecutionScope, ScopedClientOrderId, VenueId};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

use pauli_planck::{
    ClientIds, OrderRegistry, PlanckAdapter, ReconciledBook, ReconciledOrder, ReportCursor,
    ReportJournal, SymbolBinding,
};

use pauli_submit::venue::{VenueClientOrderId, VenueOrder, VenueProduct};

use planck_wire::{
    CancelReason, Canceled, Executed, Liquidity, LoginAccepted, OrderAccepted, VenueMessage,
};

fn main() -> Result<(), Box<dyn Error>> {
    let directory = artifact_directory()?;

    let ids_path = directory.join("ids.journal");
    let reports_path = directory.join("reports.journal");
    let orders_path = directory.join("orders.journal");

    let scope = ExecutionScope::new(
        VenueId::Planck,
        ExecutionEnvironment::OfflineSimulation,
        "reconciled-order-demo",
        "demo-account",
        "demo-portfolio",
    )?;

    let client_id = NonZeroU16::new(7).unwrap();

    let mut ids = ClientIds::create(&ids_path, scope.clone(), client_id)?;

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
    )?;

    let mut reports = ReportJournal::create(&reports_path, &ids, cursor.checkpoint())?;

    let mut registry = OrderRegistry::create(&orders_path, &ids, &reports)?;

    let spec = InstrumentSpec::new(
        InstrumentId::new("PAPER:BTC:USD")?,
        "BTC-USD",
        DecimalIncrement::new(NonZeroU64::MIN, 8)?,
        DecimalIncrement::new(NonZeroU64::MIN, 2)?,
        Quantity::new(1)?,
    )?;

    let adapter = PlanckAdapter::new(
        scope.clone(),
        vec![SymbolBinding::new(3, spec.clone(), NonZeroU64::MIN)],
    )?;

    let internal_id = ClientOrderId::new("paper-demo-001")?;

    let key = ScopedClientOrderId::new(scope.clone(), internal_id.clone());

    let wire_id = ids.allocate(&key)?;

    let order = NewOrder::new(
        internal_id,
        spec.id().clone(),
        Side::Buy,
        Quantity::new(10)?,
        OrderKind::Limit {
            price: PriceTicks::new(10_004)?,
        },
        TimeInForce::Day,
    );

    let request = VenueOrder::new(
        scope.clone(),
        order,
        spec,
        NonZeroU64::MIN,
        VenueProduct::PlanckSymbol(3),
        VenueClientOrderId::Planck(wire_id),
        false,
    )?;

    registry.register(&ids, &reports, &adapter, &request)?;

    println!("Pauli reconciled order demonstration");
    println!("Mode: offline simulation");
    println!("Artifacts: {}", directory.display());
    println!("Registered wire client ID: {wire_id}");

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
        cursor.observe(message, |current, report, next| {
            reports.append(current, report, next)
        })?;

        let book = ReconciledBook::rebuild(&registry, &reports)?;

        let order = book.get(wire_id.get()).unwrap();

        println!(
            "After {:?}: {:?}, filled={}, open={:?}",
            message.msg_type(),
            order.status(),
            order.filled_lots(),
            order.open_lots(),
        );
    }

    let before = ReconciledBook::rebuild(&registry, &reports)?;

    let before_order = before.get(wire_id.get()).unwrap();

    verify_terminal(before_order);

    drop(registry);
    drop(reports);
    drop(ids);

    println!("Recovering all three journals...");

    let recovered_ids = ClientIds::recover(&ids_path, scope, client_id)?;

    let recovered_reports = ReportJournal::recover(&reports_path, &recovered_ids)?;

    let recovered_registry =
        OrderRegistry::recover(&orders_path, &recovered_ids, &recovered_reports)?;

    let recovered_book = ReconciledBook::rebuild(&recovered_registry, &recovered_reports)?;

    let recovered_order = recovered_book.by_venue_order_id(55).unwrap();

    verify_terminal(recovered_order);

    assert_eq!(before_order.binding(), recovered_order.binding());

    assert_eq!(before_order.executions(), recovered_order.executions());

    assert_eq!(before.checkpoint(), recovered_book.checkpoint());

    assert_eq!(recovered_ids.lookup(&key)?, Some(wire_id));

    println!("Recovered status: {:?}", recovered_order.status());

    println!(
        "Original lots: {}",
        recovered_order.binding().order().quantity().lots()
    );

    println!("Executed lots: {}", recovered_order.filled_lots());

    println!("Cancelled lots: {}", recovered_order.cancelled_lots());

    println!("Open lots: {}", recovered_order.open_lots().unwrap());

    println!("Unique executions: {}", recovered_order.execution_count());

    println!("Next report: {}", recovered_book.checkpoint().next_report());

    println!("Economic reconciliation: PASSED");
    println!("Deterministic recovery: PASSED");
    println!("No network connection was established.");
    println!("No order was submitted.");

    Ok(())
}

fn verify_terminal(order: &ReconciledOrder) {
    assert_eq!(order.status(), OrderStatus::Cancelled);
    assert_eq!(order.filled_lots(), 4);
    assert_eq!(order.cancelled_lots(), 6);
    assert_eq!(order.open_lots(), Some(0));
    assert_eq!(order.execution_count(), 1);

    assert_eq!(
        order.filled_lots() + order.cancelled_lots(),
        order.binding().order().quantity().lots()
    );
}

fn artifact_directory() -> Result<PathBuf, Box<dyn Error>> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();

    let root = PathBuf::from("artifacts/planck-reconciled-order");

    fs::create_dir_all(&root)?;

    let directory = root.join(format!("{}-{now}", std::process::id(),));

    fs::create_dir(&directory)?;

    Ok(directory)
}
