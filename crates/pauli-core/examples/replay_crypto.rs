//! Offline reconstruction of a fictional crypto order history.

use std::error::Error;
use std::num::{NonZeroU64, NonZeroUsize};

use pauli_core::execution::{ExecutionId, Fill};
use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::lifecycle::OrderEvent;
use pauli_core::replay::{RecordAction, ReplayRecord, replay};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

fn main() -> Result<(), Box<dyn Error>> {
    // Illustrative increments, not exchange product specifications.
    let spec = InstrumentSpec::new(
        InstrumentId::new("CRYPTO:SPOT:BTC:USD")?,
        "BTC-USD",
        DecimalIncrement::new(NonZeroU64::new(100).expect("positive"), 8)?,
        DecimalIncrement::new(NonZeroU64::new(1).expect("positive"), 2)?,
        Quantity::new(10)?,
    )?;

    let id = ClientOrderId::new("replay-btc-0001")?;
    let quantity = Quantity::new(1_000)?;
    let price = PriceTicks::new(9_000_000)?;

    let order = NewOrder::new(
        id.clone(),
        spec.id().clone(),
        Side::Buy,
        quantity,
        OrderKind::Limit { price },
        TimeInForce::GoodTillCancelled,
    );

    spec.validate_order(&order)?;

    println!(
        "Offline order: product={} quantity={} limit={}",
        spec.destination_symbol(),
        spec.format_quantity(quantity),
        spec.format_price(price),
    );

    let records = vec![
        ReplayRecord::new(1, RecordAction::Register(order)),
        record(2, &id, OrderEvent::SubmissionStarted),
        record(3, &id, OrderEvent::SubmissionUncertain),
        record(4, &id, OrderEvent::Acknowledged),
        record(
            5,
            &id,
            OrderEvent::Execution(Fill::new(
                id.clone(),
                ExecutionId::new("replay-exec-0001")?,
                Quantity::new(400)?,
                PriceTicks::new(8_999_999)?,
            )),
        ),
    ];

    let manager = replay(NonZeroUsize::new(100).expect("positive capacity"), &records)?;

    let tracked = manager.get(&id).expect("replayed order exists");

    println!(
        "Reconstructed: status={:?} filled={} unfilled={} executions={}",
        tracked.status(),
        spec.quantity_increment()
            .format_count(tracked.filled_lots()),
        spec.quantity_increment()
            .format_count(tracked.unfilled_lots()),
        tracked.execution_count(),
    );

    Ok(())
}

fn record(sequence: u64, id: &ClientOrderId, event: OrderEvent) -> ReplayRecord {
    ReplayRecord::new(
        sequence,
        RecordAction::Event {
            client_order_id: id.clone(),
            event,
        },
    )
}
