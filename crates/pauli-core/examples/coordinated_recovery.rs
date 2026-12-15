//! Coordinates validated state changes with a disk journal.
//!
//! This demonstration performs no network operations.

use std::error::Error;
use std::num::NonZeroUsize;
use std::path::PathBuf;

use pauli_core::coordinator::Coordinator;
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
        .ok_or("provide one new journal path")?;

    if arguments.next().is_some() {
        return Err("expected exactly one journal path".into());
    }

    let capacity = NonZeroUsize::new(100).expect("positive capacity");
    let id = ClientOrderId::new("coordinated-btc-0001")?;

    {
        let mut coordinator = Coordinator::create(&path, capacity)?;

        coordinator.register(NewOrder::new(
            id.clone(),
            InstrumentId::new("CRYPTO:SPOT:BTC:USD")?,
            Side::Buy,
            Quantity::new(1_000)?,
            OrderKind::Limit {
                price: PriceTicks::new(9_000_000)?,
            },
            TimeInForce::GoodTillCancelled,
        ))?;

        // This invalid change must affect neither state nor journal.
        let rejected = coordinator.apply(&id, OrderEvent::CancelRequested).is_err();

        println!(
            "Invalid transition rejected={} committed_sequence={}",
            rejected,
            coordinator.last_sequence(),
        );

        coordinator.apply(&id, OrderEvent::SubmissionStarted)?;
        coordinator.apply(&id, OrderEvent::SubmissionUncertain)?;

        println!(
            "Committed order={} status={:?} sequence={}",
            id,
            coordinator.get(&id).expect("registered order").status(),
            coordinator.last_sequence(),
        );
    }

    let records = read_records(&path, 100)?;
    let recovered = replay(capacity, &records)?;

    println!(
        "Recovered order={} status={:?} records={}",
        id,
        recovered.get(&id).expect("recovered order").status(),
        records.len(),
    );

    Ok(())
}
