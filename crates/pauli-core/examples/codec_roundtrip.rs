//! Encodes, decodes and replays a fictional order history.
//!
//! No filesystem or network operations occur.

use std::error::Error;
use std::num::NonZeroUsize;

use pauli_core::codec::{decode, encode};
use pauli_core::lifecycle::OrderEvent;
use pauli_core::replay::{RecordAction, ReplayRecord, replay};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};

fn main() -> Result<(), Box<dyn Error>> {
    let id = ClientOrderId::new("codec-btc-0001")?;

    let original = vec![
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
        ReplayRecord::new(
            2,
            RecordAction::Event {
                client_order_id: id.clone(),
                event: OrderEvent::SubmissionStarted,
            },
        ),
        ReplayRecord::new(
            3,
            RecordAction::Event {
                client_order_id: id.clone(),
                event: OrderEvent::SubmissionUncertain,
            },
        ),
    ];

    let mut recovered = Vec::new();

    for record in &original {
        let line = encode(record)?;
        println!("{line}");
        recovered.push(decode(&line)?);
    }

    assert_eq!(recovered, original);

    let manager = replay(
        NonZeroUsize::new(100).expect("positive capacity"),
        &recovered,
    )?;

    let tracked = manager.get(&id).expect("replayed order exists");

    println!("Recovered order={} status={:?}", id, tracked.status(),);

    Ok(())
}
