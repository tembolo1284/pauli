//! Offline execution normalization and lifecycle preview.
//!
//! No credentials, network operations or journal writes are used.

use std::error::Error;
use std::num::NonZeroU64;

use pauli_coinbase::history::HistoricalFill;
use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::lifecycle::{OrderEvent, TrackedOrder};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};
use pauli_reconcile::build_execution_plan;

fn main() -> Result<(), Box<dyn Error>> {
    let instrument = InstrumentId::new("CRYPTO:SPOT:BTC:USD")?;

    // Illustrative metadata and prices, not a live trading request.
    let spec = InstrumentSpec::new(
        instrument.clone(),
        "BTC-USD",
        DecimalIncrement::new(NonZeroU64::new(1).expect("positive"), 8)?,
        DecimalIncrement::new(NonZeroU64::new(1).expect("positive"), 2)?,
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

    let first = source_fill("entry-1", "0.00000040");
    let second = source_fill("entry-2", "0.00000060");

    let plan = build_execution_plan(
        &spec,
        tracked.order(),
        "demo-venue-1",
        &[first.clone(), first, second],
    )?;

    println!("Unique normalized executions: {}", plan.executions().len());
    println!("Repeated source reports: {}", plan.duplicate_reports());

    for execution in plan.executions() {
        println!(
            "Execution={} lots={} ticks={}",
            execution.fill.execution_id(),
            execution.fill.quantity().lots(),
            execution.fill.price().ticks(),
        );
    }

    let candidate = plan.preview(&tracked)?;
    let repeated = plan.preview(&candidate)?;

    println!(
        "Original: status={:?} filled_lots={}",
        tracked.status(),
        tracked.filled_lots(),
    );

    println!(
        "Preview: status={:?} filled_lots={}",
        candidate.status(),
        candidate.filled_lots(),
    );

    println!(
        "Repeated preview: filled_lots={} executions={}",
        repeated.filled_lots(),
        repeated.execution_count(),
    );

    println!("Offline preview complete; original state remains unchanged.");

    Ok(())
}

fn source_fill(entry_id: &str, size: &str) -> HistoricalFill {
    HistoricalFill {
        entry_id: entry_id.to_owned(),
        trade_id: format!("trade-{entry_id}"),
        order_id: "demo-venue-1".to_owned(),
        product_id: "BTC-USD".to_owned(),
        side: "BUY".to_owned(),
        price: "89999.99".to_owned(),
        size: size.to_owned(),
        size_in_quote: false,
        commission: "0.001".to_owned(),
        trade_time: "2026-12-01T12:00:00Z".to_owned(),
    }
}
