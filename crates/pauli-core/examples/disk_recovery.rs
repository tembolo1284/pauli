//! Writes a new journal, closes it, then reconstructs order state.
//!
//! Usage:
//! cargo run -p pauli-core --example disk_recovery -- /tmp/pauli-demo.bin
//!
//! The destination must not already exist.

use std::error::Error;
use std::num::NonZeroUsize;
use std::path::PathBuf;

use pauli_core::journal::{JournalWriter, read_records};
use pauli_core::lifecycle::OrderEvent;
use pauli_core::replay::{RecordAction, ReplayRecord, replay};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args_os().skip(1);

    let path = arguments
        .next()
        .map(PathBuf::from)
        .ok_or("provide a new journal path as the only argument")?;

    if arguments.next().is_some() {
        return Err("expected exactly one journal path".into());
    }

    let id = ClientOrderId::new("disk-btc-0001")?;

    let records = vec![
        ReplayRecord::new(
            1,
            RecordAction::Register(NewOrder::new(
                id.clone(),
                InstrumentId::new("CRYPTO:SPOT:BTC:USD")?,
                Side::Buy,
                Quantity::new(1_000)?,
                OrderKind::Limit {
                    price: PriceTicks::new(9_000_000)?,
                },
                TimeInForce::GoodTillCancelled,
            )),
        ),
        event(2, &id, OrderEvent::SubmissionStarted),
        event(3, &id, OrderEvent::SubmissionUncertain),
    ];

    {
        let mut writer = JournalWriter::create(&path)?;

        for record in &records {
            writer.append(record)?;
        }

        println!(
            "Synchronized {} records to {}",
            writer.last_sequence(),
            path.display(),
        );
    }

    let recovered = read_records(&path, 100)?;

    let manager = replay(
        NonZeroUsize::new(100).expect("positive capacity"),
        &recovered,
    )?;

    let tracked = manager.get(&id).expect("recovered order exists");

    println!("Recovered order={} status={:?}", id, tracked.status(),);

    Ok(())
}

fn event(sequence: u64, id: &ClientOrderId, event: OrderEvent) -> ReplayRecord {
    ReplayRecord::new(
        sequence,
        RecordAction::Event {
            client_order_id: id.clone(),
            event,
        },
    )
}
