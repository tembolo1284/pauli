//! Offline demonstration. No market data or order submission occurs.
//!
//! Numeric conventions below are illustrative, not exchange metadata.

use std::error::Error;
use std::num::NonZeroUsize;

use pauli_core::execution::{ExecutionId, Fill};
use pauli_core::lifecycle::OrderEvent;
use pauli_core::manager::OrderManager;
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

fn main() -> Result<(), Box<dyn Error>> {
    let mut manager = OrderManager::new(NonZeroUsize::new(100).expect("capacity is positive"));

    let order_id = ClientOrderId::new("demo-btc-0001")?;

    // Illustrative conventions:
    // 1 lot = 0.000001 BTC.
    // 1 price tick = 0.01 USD per BTC.
    //
    // This represents 0.001 BTC with a $90,000 limit.
    // The price is a fictional demonstration value.
    let order = NewOrder::new(
        order_id.clone(),
        InstrumentId::new("CRYPTO:SPOT:BTC:USD")?,
        Side::Buy,
        Quantity::new(1_000)?,
        OrderKind::Limit {
            price: PriceTicks::new(9_000_000)?,
        },
        TimeInForce::GoodTillCancelled,
    );

    manager.register(order)?;
    show(&manager, &order_id);

    manager.apply(&order_id, OrderEvent::SubmissionStarted)?;
    manager.apply(&order_id, OrderEvent::SubmissionUncertain)?;
    show(&manager, &order_id);

    // A later destination response resolves the uncertain submission.
    manager.apply(&order_id, OrderEvent::Acknowledged)?;

    let first_fill = Fill::new(
        order_id.clone(),
        ExecutionId::new("demo-exec-0001")?,
        Quantity::new(400)?,
        PriceTicks::new(8_999_999)?,
    );

    manager.apply(&order_id, OrderEvent::Execution(first_fill.clone()))?;

    let outcome = manager.apply(&order_id, OrderEvent::Execution(first_fill))?;

    println!("Repeated execution: {outcome:?}");
    show(&manager, &order_id);

    manager.apply(&order_id, OrderEvent::CancelRequested)?;
    manager.apply(&order_id, OrderEvent::CancelConfirmed)?;

    // An execution that occurred before cancellation can arrive later.
    manager.apply(
        &order_id,
        OrderEvent::Execution(Fill::new(
            order_id.clone(),
            ExecutionId::new("demo-exec-0002")?,
            Quantity::new(100)?,
            PriceTicks::new(8_999_998)?,
        )),
    )?;

    show(&manager, &order_id);

    Ok(())
}

fn show(manager: &OrderManager, id: &ClientOrderId) {
    let tracked = manager.get(id).expect("demo order remains registered");

    println!(
        "order={} status={:?} filled_lots={} unfilled_lots={} executions={}",
        id,
        tracked.status(),
        tracked.filled_lots(),
        tracked.unfilled_lots(),
        tracked.execution_count(),
    );
}
