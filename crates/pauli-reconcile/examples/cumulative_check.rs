//! Offline cumulative execution comparison.

use std::error::Error;
use std::num::NonZeroU64;

use pauli_coinbase::history::{HistoricalFill, HistoricalOrder};
use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::lifecycle::{OrderEvent, TrackedOrder};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};
use pauli_reconcile::build_execution_plan;
use pauli_reconcile::cumulative::check_cumulative;

fn main() -> Result<(), Box<dyn Error>> {
    let instrument = InstrumentId::new("CRYPTO:SPOT:BTC:USD")?;

    let spec = InstrumentSpec::new(
        instrument.clone(),
        "BTC-USD",
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 8)?,
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 2)?,
        Quantity::new(1)?,
    )?;

    let mut tracked = TrackedOrder::new(NewOrder::new(
        ClientOrderId::new("demo-client-1")?,
        instrument,
        Side::Buy,
        Quantity::new(100)?,
        OrderKind::Limit {
            price: PriceTicks::new(9_000_000)?,
        },
        TimeInForce::GoodTillCancelled,
    ));

    tracked.apply(OrderEvent::SubmissionStarted)?;
    tracked.apply(OrderEvent::SubmissionUncertain)?;

    let source = HistoricalFill {
        entry_id: "entry-1".to_owned(),
        trade_id: "trade-1".to_owned(),
        order_id: "demo-venue-1".to_owned(),
        product_id: "BTC-USD".to_owned(),
        side: "BUY".to_owned(),
        price: "89999.99".to_owned(),
        size: "0.00000040".to_owned(),
        size_in_quote: false,
        commission: "0".to_owned(),
        trade_time: "2026-12-01T12:00:00Z".to_owned(),
    };

    let plan = build_execution_plan(&spec, tracked.order(), "demo-venue-1", &[source])?;

    for (status, filled_size) in [
        ("OPEN", "0.00000040"),
        ("FILLED", "0.00000100"),
        ("OPEN", "0.00000030"),
        ("FILLED", "0.00000040"),
    ] {
        let destination = HistoricalOrder {
            order_id: "demo-venue-1".to_owned(),
            client_order_id: "demo-client-1".to_owned(),
            product_id: "BTC-USD".to_owned(),
            side: "BUY".to_owned(),
            status: status.to_owned(),
            filled_size: filled_size.to_owned(),
        };

        let result = check_cumulative(&spec, &plan, &tracked, &destination)?;

        println!(
            "status={} quantity={:?} status_check={:?} consistent={}",
            status,
            result.quantity,
            result.status,
            result.is_consistent(),
        );
    }

    println!("Offline comparison complete; original state unchanged.");

    Ok(())
}
