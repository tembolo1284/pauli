//! Read-only live snapshot collection and buy preflight.
//!
//! Usage:
//! cargo run -p pauli-intent --example live_preflight -- \
//!     ENV_FILE PRODUCT LOTS LIMIT_TICKS
//!
//! Lots and ticks use the product increments returned by Coinbase.
//!
//! The approval is an explicitly simulated risk decision.
//! No order is submitted and no funds are reserved.

use std::error::Error;
use std::num::NonZeroU64;
use std::time::{SystemTime, UNIX_EPOCH};

use pauli_coinbase::PublicClient;
use pauli_coinbase::authenticated::ReadOnlyClient;
use pauli_core::{ClientOrderId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce};
use pauli_intent::approval::RiskApproval;
use pauli_intent::collection::collect_context;
use pauli_intent::context::PreflightPolicy;
use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::intent::OrderIntent;
use pauli_intent::preflight::check_preflight;
use pauli_intent::preparation::ExecutionLimits;

fn now_seconds() -> Result<u64, Box<dyn Error>> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

fn main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();

    if arguments.len() != 4 {
        return Err("provide ENV_FILE PRODUCT LOTS LIMIT_TICKS".into());
    }

    let lots: u64 = arguments[2].parse()?;
    let ticks: u64 = arguments[3].parse()?;

    let public = PublicClient::new()?;
    let private = ReadOnlyClient::from_env_file(&arguments[0])?;

    let collected = collect_context(&public, &private, &arguments[1])?;

    println!("Collected Coinbase product, portfolio and balance evidence");
    println!("Product: {}", collected.context.product.product_id);
    println!(
        "Quote currency: {}",
        collected.context.product.quote_currency
    );

    if collected.context.product.quote_currency != "USD" {
        return Err("this example currently supports USD quote products only".into());
    }

    let now = now_seconds()?;

    let intent = OrderIntent::new(
        ExecutionIdentity::new(
            "live-readonly-proposal",
            "spot-leg",
            &collected.context.binding.portfolio_id,
        )?,
        NewOrder::new(
            ClientOrderId::new(format!("readonly-{now}"))?,
            collected.instrument.id().clone(),
            Side::Buy,
            Quantity::new(lots)?,
            OrderKind::Limit {
                price: PriceTicks::new(ticks)?,
            },
            TimeInForce::GoodTillCancelled,
        ),
        collected.instrument,
        true,
    )?;

    // Simulated approval only. A real riskrt integration is still needed.
    let approval = RiskApproval::from_trusted_service(
        ClientOrderId::new("simulated-readonly-approval")?,
        intent.fingerprint(),
        now,
        now.checked_add(60).ok_or("approval timestamp overflow")?,
    )?;

    // Example policy: at most $25 limit-price notional, excluding fees.
    let limits = ExecutionLimits::new(
        NonZeroU64::new(lots).ok_or("lots must be positive")?,
        NonZeroU64::new(2_500).unwrap(),
        2,
    )?;

    let assessment = check_preflight(
        &intent,
        &approval,
        &limits,
        &collected.context,
        PreflightPolicy {
            max_snapshot_age_seconds: 60,
            fee_buffer_basis_points: 100,
        },
        now_seconds()?,
    )?;

    println!("Snapshot preflight passed with a simulated risk approval");
    println!(
        "Required with configured buffer: {} {}",
        assessment.required_with_buffer, assessment.required_currency,
    );
    println!(
        "Trade permission available: {}",
        assessment.trade_permission_available,
    );

    println!(
        "{}",
        serde_json::to_string_pretty(assessment.prepared.payload())?
    );

    println!("Read-only run complete; no order submitted or funds reserved.");

    Ok(())
}
