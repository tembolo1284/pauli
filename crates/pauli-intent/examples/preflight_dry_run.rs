//! Offline preflight using fictional product and balance snapshots.
//!
//! No credentials are loaded and no HTTP requests are sent.

use std::error::Error;
use std::num::NonZeroU64;

use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::{
    ClientOrderId, InstrumentId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce,
};
use pauli_intent::approval::RiskApproval;
use pauli_intent::context::{PreflightContext, PreflightPolicy};
use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::intent::OrderIntent;
use pauli_intent::preflight::check_preflight;
use pauli_intent::preparation::ExecutionLimits;

fn main() -> Result<(), Box<dyn Error>> {
    let context: PreflightContext =
        serde_json::from_str(include_str!("../fixtures/preflight.json"))?;

    let instrument = InstrumentId::new("CRYPTO:SPOT:BTC:USD")?;

    // Illustrative metadata matching the offline fixture.
    let spec = InstrumentSpec::new(
        instrument.clone(),
        "BTC-USD",
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 8)?,
        DecimalIncrement::new(NonZeroU64::new(1).unwrap(), 2)?,
        Quantity::new(1)?,
    )?;

    let intent = OrderIntent::new(
        ExecutionIdentity::new("demo-proposal-1", "spot-leg", &context.binding.portfolio_id)?,
        NewOrder::new(
            ClientOrderId::new("demo-preflight-order-1")?,
            instrument,
            Side::Buy,
            Quantity::new(10_000)?,
            OrderKind::Limit {
                price: PriceTicks::new(9_000_000)?,
            },
            TimeInForce::GoodTillCancelled,
        ),
        spec,
        true,
    )?;

    // Offline approval fixture, not a real riskrt decision.
    let approval = RiskApproval::from_trusted_service(
        ClientOrderId::new("demo-approval-1")?,
        intent.fingerprint(),
        1_000,
        1_060,
    )?;

    let limits = ExecutionLimits::new(
        NonZeroU64::new(10_000).unwrap(),
        NonZeroU64::new(1_000).unwrap(),
        2,
    )?;

    let assessment = check_preflight(
        &intent,
        &approval,
        &limits,
        &context,
        PreflightPolicy {
            max_snapshot_age_seconds: 30,
            fee_buffer_basis_points: 100,
        },
        1_010,
    )?;

    println!("Offline snapshot preflight passed");
    println!(
        "Limit-price notional: {} {}",
        assessment.limit_notional, assessment.required_currency,
    );
    println!(
        "Required with configured buffer: {} {}",
        assessment.required_with_buffer, assessment.required_currency,
    );
    println!(
        "Available: {} {}",
        assessment.available_balance, assessment.required_currency,
    );
    println!(
        "Trade permission available: {}",
        assessment.trade_permission_available,
    );

    println!(
        "{}",
        serde_json::to_string_pretty(assessment.prepared.payload())?
    );

    println!("Offline checks complete; no balance reservation or submission.");

    Ok(())
}
