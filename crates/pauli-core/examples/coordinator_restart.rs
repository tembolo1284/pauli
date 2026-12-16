//! Demonstrates coordinator restart and execution deduplication.
//!
//! Pass a new standalone journal path.

use std::error::Error;
use std::num::NonZeroUsize;
use std::path::PathBuf;

use pauli_core::coordinator::Coordinator;
use pauli_core::execution::{ExecutionId, Fill};
use pauli_core::journal::read_records;
use pauli_core::lifecycle::OrderEvent;
use pauli_core::replay::replay;
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args_os().skip(1);

    let path = arguments
        .next()
        .map(PathBuf::from)
        .ok_or("provide one new standalone journal path")?;

    if arguments.next().is_some() {
        return Err("expected exactly one journal path".into());
    }

    let capacity = NonZeroUsize::new(100).expect("positive capacity");
    let id = ClientOrderId::new("restart-client-1")?;

    let first_fill = Fill::new(
        id.clone(),
        ExecutionId::new("entry-1")?,
        Quantity::new(40)?,
        PriceTicks::new(8_999_999)?,
    );

    {
        let mut coordinator = Coordinator::create(&path, capacity)?;

        coordinator.register(NewOrder::new(
            id.clone(),
            InstrumentId::new("CRYPTO:SPOT:BTC:USD")?,
            Side::Buy,
            Quantity::new(100)?,
            OrderKind::Limit {
                price: PriceTicks::new(9_000_000)?,
            },
            TimeInForce::GoodTillCancelled,
        ))?;

        coordinator.apply(&id, OrderEvent::SubmissionStarted)?;
        coordinator.apply(&id, OrderEvent::SubmissionUncertain)?;
    }

    {
        let mut coordinator = Coordinator::open_existing(&path, capacity, 100)?;

        println!(
            "First restart: status={:?} sequence={}",
            coordinator.get(&id).expect("recovered order").status(),
            coordinator.last_sequence(),
        );

        coordinator.apply(&id, OrderEvent::Acknowledged)?;

        coordinator.apply(&id, OrderEvent::Execution(first_fill.clone()))?;
    }

    {
        let mut coordinator = Coordinator::open_existing(&path, capacity, 100)?;

        let duplicate = coordinator.apply(&id, OrderEvent::Execution(first_fill))?;

        println!("Repeated execution after restart: {duplicate:?}");

        coordinator.apply(
            &id,
            OrderEvent::Execution(Fill::new(
                id.clone(),
                ExecutionId::new("entry-2")?,
                Quantity::new(60)?,
                PriceTicks::new(8_999_999)?,
            )),
        )?;
    }

    let records = read_records(&path, 100)?;
    let recovered = replay(capacity, &records)?;
    let tracked = recovered.get(&id).expect("final recovered order");

    println!(
        "Final: status={:?} filled_lots={} executions={} records={}",
        tracked.status(),
        tracked.filled_lots(),
        tracked.execution_count(),
        records.len(),
    );

    println!("Offline restart complete; no orders submitted.");

    Ok(())
}
