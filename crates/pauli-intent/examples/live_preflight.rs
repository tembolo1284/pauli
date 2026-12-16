//! Live snapshot preflight with optional venue preview.
//!
//! Usage:
//! cargo run -p pauli-intent --example live_preflight -- \
//!     ENV_FILE PRODUCT LOTS LIMIT_TICKS [--venue-preview]
//!
//! The optional request goes only to Coinbase's preview endpoint.
//! A local insufficient-balance rejection remains a rejection even if
//! the preview request is performed.
//!
//! Risk approval is simulated. No order creation is implemented.

use std::error::Error;
use std::num::NonZeroU64;
use std::time::{SystemTime, UNIX_EPOCH};

use pauli_coinbase::PublicClient;
use pauli_coinbase::authenticated::{PreviewRequest, ReadOnlyClient};
use pauli_core::{ClientOrderId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce};
use pauli_intent::approval::RiskApproval;
use pauli_intent::collection::collect_context;
use pauli_intent::context::PreflightPolicy;
use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::intent::OrderIntent;
use pauli_intent::preflight::{PreflightDecision, evaluate_preflight};
use pauli_intent::preparation::{ExecutionLimits, prepare_order};

fn now_seconds() -> Result<u64, Box<dyn Error>> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

fn main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();

    let venue_preview = match arguments.as_slice() {
        [_, _, _, _] => false,
        [_, _, _, _, flag] if flag == "--venue-preview" => true,
        _ => {
            return Err("provide ENV_FILE PRODUCT LOTS LIMIT_TICKS \
                 [--venue-preview]"
                .into());
        }
    };

    let lots: u64 = arguments[2].parse()?;
    let ticks: u64 = arguments[3].parse()?;

    let public = PublicClient::new()?;
    let private = ReadOnlyClient::from_env_file(&arguments[0])?;

    let collected = collect_context(&public, &private, &arguments[1])?;

    println!("Collected Coinbase product, portfolio and balance evidence");
    println!("Product: {}", collected.context.product.product_id);

    if collected.context.product.quote_currency != "USD" {
        return Err("this example supports USD quote products only".into());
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

    let approval = RiskApproval::from_trusted_service(
        ClientOrderId::new("simulated-readonly-approval")?,
        intent.fingerprint(),
        now,
        now.checked_add(60).ok_or("approval timestamp overflow")?,
    )?;

    let limits = ExecutionLimits::new(
        NonZeroU64::new(lots).ok_or("lots must be positive")?,
        NonZeroU64::new(2_500).unwrap(),
        2,
    )?;

    let decision = evaluate_preflight(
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

    let local_passed = match decision {
        PreflightDecision::Passed(assessment) => {
            println!("Local snapshot preflight: passed");
            println!(
                "Required: {} {}",
                assessment.required_with_buffer, assessment.required_currency,
            );
            println!(
                "Available: {} {}",
                assessment.available_balance, assessment.required_currency,
            );
            true
        }
        PreflightDecision::Rejected(rejection) => {
            println!("Local snapshot preflight: {:?}", rejection.code);
            println!(
                "Required: {} {}",
                rejection.required_with_buffer, rejection.currency,
            );
            println!(
                "Available: {} {}",
                rejection.available_balance, rejection.currency,
            );
            false
        }
    };

    if !venue_preview {
        println!("No venue preview requested; no order submitted.");

        if !local_passed {
            return Err("local preflight rejected the proposed order".into());
        }

        return Ok(());
    }

    println!("Requesting venue simulation only; local decision remains in force");

    // This constructs a previewable payload. It does not override the
    // balance rejection or create a submission authorization.
    let prepared = prepare_order(&intent, &approval, &limits, now_seconds()?)?;

    let request = PreviewRequest::from_order_payload(serde_json::to_value(prepared.payload())?)?;

    let preview = private.preview_order(&request)?;

    println!("Venue preview received");
    println!("Venue errors: {:?}", preview.errs);
    println!("Venue warnings: {:?}", preview.warning);
    println!("Clean venue preview: {}", preview.has_clean_preview());

    if let Some(value) = &preview.order_total {
        println!("Venue order total: {value}");
    }

    if let Some(value) = &preview.commission_total {
        println!("Venue commission estimate: {value}");
    }

    println!("Preview complete; no order submitted or funds reserved.");

    if !local_passed || !preview.has_clean_preview() {
        return Err("local rejection or venue preview requires investigation".into());
    }

    Ok(())
}
