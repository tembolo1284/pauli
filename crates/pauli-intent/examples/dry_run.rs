//! Offline intent, approval and Coinbase payload demonstration.
//!
//! Prices, portfolio identity and approval are fictional.
//! No credentials are loaded and no HTTP requests are sent.

use std::error::Error;
use std::num::NonZeroU64;

use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};
use pauli_intent::approval::RiskApproval;
use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::intent::OrderIntent;
use pauli_intent::preparation::{ExecutionLimits, prepare_order};

fn main() -> Result<(), Box<dyn Error>> {
    let instrument = InstrumentId::new("CRYPTO:SPOT:BTC:USD")?;

    let spec = InstrumentSpec::new(
        instrument.clone(),
        "BTC-USD",
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 8)?,
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 2)?,
        Quantity::new(1)?,
    )?;

    let intent = OrderIntent::new(
        ExecutionIdentity::new(
            "demo-basis-proposal-1",
            "spot-leg",
            "11111111-1111-1111-1111-111111111111",
        )?,
        NewOrder::new(
            ClientOrderId::new("demo-order-1")?,
            instrument,
            Side::Buy,
            Quantity::new(1_000)?,
            OrderKind::Limit {
                price: PriceTicks::new(9_000_000)?,
            },
            TimeInForce::GoodTillCancelled,
        ),
        spec,
        true,
    )?;

    let now = 1_000;

    // Offline fixture only. This is not a real riskrt approval.
    let approval = RiskApproval::from_trusted_service(
        ClientOrderId::new("demo-approval-1")?,
        intent.fingerprint(),
        now,
        now + 60,
    )?;

    let limits = ExecutionLimits::new(
        NonZeroU64::new(1_000).unwrap(),
        NonZeroU64::new(100).unwrap(),
        2,
    )?;

    let prepared = prepare_order(&intent, &approval, &limits, now)?;

    println!("Offline execution preparation");
    println!("Destination: {}", intent.destination());
    println!("Proposal: {}", intent.identity().proposal_id());
    println!("Leg: {}", intent.identity().leg_id());
    println!("Fingerprint: {}", intent.fingerprint());
    println!("Approval: {}", approval.approval_id());

    println!(
        "Limit-price notional: {} quote atoms at scale {}",
        prepared.notional_quote_atoms(),
        prepared.quote_scale(),
    );

    println!("{}", serde_json::to_string_pretty(prepared.payload())?);

    println!(
        "Dry run complete. Balance checks, live venue constraints and \
         authenticated risk approval remain required."
    );

    Ok(())
}
