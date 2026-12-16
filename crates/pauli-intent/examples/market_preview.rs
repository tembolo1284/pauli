//! Live market-aware preview with immutable evidence.
//!
//! Usage:
//! cargo run -p pauli-intent --example market_preview -- \
//!     ENV_FILE PRODUCT LOTS NEW_EVIDENCE_PATH
//!
//! No order creation is implemented. Risk approval is simulated.

use std::error::Error;
use std::num::NonZeroU64;

use pauli_coinbase::PublicClient;
use pauli_coinbase::authenticated::{PreviewRequest, ReadOnlyClient};
use pauli_coinbase::book::now_millis;
use pauli_core::{ClientOrderId, NewOrder, OrderKind, Quantity, Side, TimeInForce};
use pauli_intent::approval::RiskApproval;
use pauli_intent::collection::collect_context;
use pauli_intent::context::PreflightPolicy;
use pauli_intent::evidence::{read_preview_evidence, save_preview_evidence};
use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::intent::OrderIntent;
use pauli_intent::market::{MarketPolicy, check_post_only_limit, passive_limit};
use pauli_intent::preflight::{PreflightDecision, evaluate_preflight};
use pauli_intent::preparation::{ExecutionLimits, prepare_order};

fn main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();

    if arguments.len() != 4 {
        return Err("provide ENV_FILE PRODUCT LOTS NEW_EVIDENCE_PATH".into());
    }

    let lots: u64 = arguments[2].parse()?;
    let public = PublicClient::new()?;
    let private = ReadOnlyClient::from_env_file(&arguments[0])?;

    let collected = collect_context(&public, &private, &arguments[1])?;

    if collected.context.product.quote_currency != "USD" {
        return Err("this example supports USD quote products only".into());
    }

    let book = public.get_top_of_book(&arguments[1])?;

    let market_policy = MarketPolicy {
        max_quote_age_ms: 15_000,
        max_round_trip_ms: 10_000,
        max_future_skew_ms: 2_000,
        max_spread_basis_points: 100,
    };

    // Ten ticks below the observed bid. This is a demonstration policy,
    // not a strategy recommendation or a guarantee of venue acceptance.
    let price = passive_limit(
        &collected.instrument,
        &book,
        Side::Buy,
        10,
        now_millis()?,
        market_policy,
    )?;

    println!("Observed bid={} ask={}", book.bid_price, book.ask_price);
    println!(
        "Selected passive buy limit={}",
        collected.instrument.format_price(price),
    );

    let started_ms = now_millis()?;
    let now = started_ms / 1_000;

    let intent = OrderIntent::new(
        ExecutionIdentity::new(
            "market-preview-proposal",
            "spot-leg",
            &collected.context.binding.portfolio_id,
        )?,
        NewOrder::new(
            ClientOrderId::new(format!("preview-{started_ms}-{}", std::process::id()))?,
            collected.instrument.id().clone(),
            Side::Buy,
            Quantity::new(lots)?,
            OrderKind::Limit { price },
            TimeInForce::GoodTillCancelled,
        ),
        collected.instrument,
        true,
    )?;

    let approval = RiskApproval::from_trusted_service(
        ClientOrderId::new("simulated-preview-approval")?,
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
        now_millis()? / 1_000,
    )?;

    let local_passed = match decision {
        PreflightDecision::Passed(_) => {
            println!("Local snapshot preflight: passed");
            true
        }
        PreflightDecision::Rejected(rejection) => {
            println!("Local snapshot preflight: {:?}", rejection.code);
            println!(
                "Required={} {} available={} {}",
                rejection.required_with_buffer,
                rejection.currency,
                rejection.available_balance,
                rejection.currency,
            );
            false
        }
    };

    let prepared = prepare_order(&intent, &approval, &limits, now_millis()? / 1_000)?;

    check_post_only_limit(
        intent.instrument(),
        &book,
        Side::Buy,
        price,
        now_millis()?,
        market_policy,
    )?;

    let request = PreviewRequest::from_order_payload(serde_json::to_value(prepared.payload())?)?;

    let preview = private.preview_order(&request)?;

    println!("Venue errors: {:?}", preview.errs);
    println!("Venue warnings: {:?}", preview.warning);
    println!("Clean venue preview: {}", preview.has_clean_preview());

    save_preview_evidence(
        &arguments[3],
        &intent,
        &prepared,
        &book,
        &preview,
        local_passed,
        now_millis()?,
    )?;

    read_preview_evidence(&arguments[3], intent.fingerprint())?;

    println!("Preview evidence saved and verified: {}", arguments[3]);
    println!("Intent fingerprint: {}", intent.fingerprint());
    println!("No order submitted or funds reserved.");

    if !local_passed || !preview.has_clean_preview() {
        return Err("evidence saved; local or venue checks did not pass".into());
    }

    Ok(())
}
