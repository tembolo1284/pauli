//! Live market-aware preview with immutable evidence.
//!
//! Usage:
//!     ENV_FILE PRODUCT LOTS NEW_EVIDENCE_PATH
//!
//! Alternatively:
//!     ENV_FILE PRODUCT --budget-usd BUDGET NEW_EVIDENCE_PATH
//!
//! Either form optionally accepts:
//!     --offset-bps BPS
//!
//! Budget mode includes a modeled 1% fee reserve in the USD cap.
//! No order creation is implemented. Risk approval is simulated.

use std::error::Error;
use std::num::NonZeroU64;

use pauli_coinbase::PublicClient;
use pauli_coinbase::authenticated::{PreviewRequest, ReadOnlyClient};
use pauli_coinbase::book::now_millis;

use pauli_core::{ClientOrderId, NewOrder, OrderKind, Quantity, Side, TimeInForce};

use pauli_intent::approval::RiskApproval;
use pauli_intent::budget::PilotBudget;
use pauli_intent::collection::collect_context;
use pauli_intent::context::PreflightPolicy;
use pauli_intent::decimal::ExactDecimal;

use pauli_intent::evidence::{read_preview_evidence, save_preview_evidence};

use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::intent::OrderIntent;

use pauli_intent::market::{MarketPolicy, check_post_only_limit, passive_limit};

use pauli_intent::preflight::{PreflightDecision, evaluate_preflight};

use pauli_intent::preparation::{ExecutionLimits, prepare_order};

const DEFAULT_OFFSET_BPS: u32 = 5;
const MAX_OFFSET_BPS: u32 = 50;

const MIN_OFFSET_TICKS: u64 = 10;

fn main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();

    let (arguments, offset_bps) = match arguments.as_slice() {
        [base @ .., flag, value] if flag == "--offset-bps" => (base, value.parse::<u32>()?),

        other => (other, DEFAULT_OFFSET_BPS),
    };

    if !(1..=MAX_OFFSET_BPS).contains(&offset_bps) {
        return Err("offset must be between 1 and 50 basis points".into());
    }

    let (env, product, sizing, output) = match arguments {
        [env, product, lots, output] => (env, product, Sizing::Lots(lots.parse()?), output),

        [env, product, flag, budget, output] if flag == "--budget-usd" => (
            env,
            product,
            Sizing::Budget(PilotBudget::from_usd(budget)?),
            output,
        ),

        _ => {
            return Err("expected ENV_FILE PRODUCT LOTS \
                     NEW_EVIDENCE_PATH or \
                     ENV_FILE PRODUCT --budget-usd \
                     BUDGET NEW_EVIDENCE_PATH; \
                     optionally append --offset-bps BPS"
                .into());
        }
    };

    let public = PublicClient::new()?;

    let private = ReadOnlyClient::from_env_file(env)?;

    let collected = collect_context(&public, &private, product)?;

    if collected.context.product.quote_currency != "USD" {
        return Err("this example supports USD quote products only".into());
    }

    let book = public.get_top_of_book(product)?;

    let market_policy = MarketPolicy {
        max_quote_age_ms: 15_000,
        max_round_trip_ms: 10_000,
        max_future_skew_ms: 2_000,
        max_spread_basis_points: 100,
    };

    let selection_time = now_millis()?;

    // A zero-offset buy selection returns the validated
    // observed best bid in instrument price ticks.
    let bid = passive_limit(
        &collected.instrument,
        &book,
        Side::Buy,
        0,
        selection_time,
        market_policy,
    )?;

    let offset_ticks = passive_offset_ticks(bid.ticks(), offset_bps)?;

    // Round the offset upward to ensure that the selected
    // buy price is no closer to the bid than requested.
    let price = passive_limit(
        &collected.instrument,
        &book,
        Side::Buy,
        offset_ticks,
        selection_time,
        market_policy,
    )?;

    println!("Observed bid={} ask={}", book.bid_price, book.ask_price,);

    println!("Passive offset basis points: {offset_bps}");

    println!("Passive offset ticks: {offset_ticks}");

    println!(
        "Selected passive buy limit={}",
        collected.instrument.format_price(price),
    );

    let unit = collected.instrument.quantity_increment();

    let decimal_price =
        ExactDecimal::from_units(price.ticks(), collected.instrument.price_increment())?;

    let (lots, reserved_cents) = match sizing {
        Sizing::Lots(lots) => (lots, None),

        Sizing::Budget(budget) => {
            let sized = budget.size(&collected.instrument, price)?;

            println!("Rounded notional cents: {}", sized.rounded_notional_cents,);

            println!("Modeled cash reservation cents: {}", sized.reserved_cents,);

            (sized.quantity.lots(), Some(sized.reserved_cents))
        }
    };

    if lots < collected.instrument.minimum_quantity().lots() {
        return Err("quantity cannot satisfy the venue minimum".into());
    }

    let notional = ExactDecimal::from_units(lots, unit)?.checked_mul(decimal_price)?;

    let buffered = notional.with_buffer(100)?;

    println!("Quantity lots: {lots}");

    println!("Base quantity: {}", unit.format_count(lots),);

    println!("Limit notional: {notional} USD");

    println!("Required with modeled 1% fee buffer: {buffered} USD");

    let started_ms = now_millis()?;

    let now = started_ms / 1_000;

    let intent = OrderIntent::new(
        ExecutionIdentity::new(
            "market-preview-proposal",
            "spot-leg",
            &collected.context.binding.portfolio_id,
        )?,
        NewOrder::new(
            ClientOrderId::new(format!("preview-{started_ms}-{}", std::process::id(),))?,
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

    let mut local_passed = match decision {
        PreflightDecision::Passed(assessment) => {
            println!("Local snapshot preflight: passed");

            if let Some(cents) = reserved_cents {
                let required =
                    ExactDecimal::parse(&format!("{}.{:02}", cents / 100, cents % 100,))?;

                let available = ExactDecimal::parse(&assessment.available_balance)?;

                let sufficient = !available.compare(required)?.is_lt();

                if !sufficient {
                    println!(
                        "Rounded cash reservation exceeds \
                         available balance"
                    );
                }

                sufficient
            } else {
                true
            }
        }

        PreflightDecision::Rejected(rejection) => {
            println!("Local snapshot preflight: {:?}", rejection.code,);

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

    let request = PreviewRequest::from_order_payload(serde_json::to_value(prepared.payload())?)?;

    // Obtain a second observation immediately before
    // requesting the venue preview.
    //
    // Do not reprice an already prepared intent.
    // If the selected limit is no longer passive,
    // stop and require an entirely new rehearsal.
    let preview_book = public.get_top_of_book(product)?;

    println!(
        "Pre-preview bid={} ask={}",
        preview_book.bid_price, preview_book.ask_price,
    );

    check_post_only_limit(
        intent.instrument(),
        &preview_book,
        Side::Buy,
        price,
        now_millis()?,
        market_policy,
    )?;

    println!("Fresh post-only market check: passed");

    let preview_started_ms = now_millis()?;

    let preview = private.preview_order(&request)?;

    let preview_finished_ms = now_millis()?;

    let preview_elapsed_ms = preview_finished_ms
        .checked_sub(preview_started_ms)
        .ok_or("clock moved backward during preview")?;

    println!("Preview round trip: {preview_elapsed_ms} ms");

    println!("Venue errors: {:?}", preview.errs,);

    println!("Venue warnings: {:?}", preview.warning,);

    let clean_preview = preview.has_clean_preview();

    println!("Clean venue preview: {clean_preview}");

    // Retain a rejected preview even if its market
    // observation is no longer sufficiently fresh.
    //
    // Such evidence must never become approvable.
    if let Err(error) = check_post_only_limit(
        intent.instrument(),
        &preview_book,
        Side::Buy,
        price,
        preview_finished_ms,
        market_policy,
    ) {
        println!("Retained market observation rejected: {error}");

        local_passed = false;
    }

    if let Sizing::Budget(budget) = sizing {
        let budget_passed = if !clean_preview {
            // Rejected previews may omit cost estimates
            // or return empty strings. Do not attempt
            // to parse them as valid decimal amounts.
            println!(
                "Preview fee checks skipped: \
                 venue preview was not clean"
            );

            false
        } else {
            let budget = budget.amount()?;

            let budget_check = (|| -> Result<bool, Box<dyn Error>> {
                let commission_text = preview
                    .commission_total
                    .as_deref()
                    .filter(|text| !text.trim().is_empty())
                    .ok_or("preview commission unavailable")?;

                let total_text = preview
                    .order_total
                    .as_deref()
                    .filter(|text| !text.trim().is_empty())
                    .ok_or("preview order total unavailable")?;

                let commission = ExactDecimal::parse(commission_text)?;

                let total = ExactDecimal::parse(total_text)?;

                println!("Preview commission: {commission} USD");

                println!("Preview order total: {total} USD");

                if total.is_zero() {
                    return Err("preview order total must be positive".into());
                }

                let fee_limit = notional.checked_mul(ExactDecimal::parse("0.01")?)?;

                Ok(!buffered.compare(budget)?.is_gt()
                    && !commission.compare(fee_limit)?.is_gt()
                    && !total.compare(budget)?.is_gt())
            })();

            match budget_check {
                Ok(passed) => passed,

                Err(error) => {
                    println!("Preview budget check rejected: {error}");

                    false
                }
            }
        };

        println!(
            "Modeled budget and preview fee checks: \
             {budget_passed}"
        );

        local_passed &= budget_passed;
    }

    // Even in explicit-lot mode, a venue rejection
    // must not be recorded as a passing assessment.
    local_passed &= clean_preview;

    // Retain the fresh observation that was actually
    // checked immediately before requesting the preview.
    save_preview_evidence(
        output,
        &intent,
        &prepared,
        &preview_book,
        &preview,
        local_passed,
        now_millis()?,
    )?;

    read_preview_evidence(output, intent.fingerprint())?;

    println!("Preview evidence saved and verified: {output}");

    println!("Intent fingerprint: {}", intent.fingerprint(),);

    println!("No order submitted or funds reserved.");

    if !local_passed || !clean_preview {
        return Err("evidence saved; local or venue checks did not pass".into());
    }

    Ok(())
}

/// Compute ceil(bid_ticks * offset_bps / 10_000).
///
/// Integer arithmetic prevents floating-point rounding
/// from selecting a price closer to the market than
/// the requested offset.
///
/// At least MIN_OFFSET_TICKS are retained for instruments
/// where the requested basis-point distance is very small.
fn passive_offset_ticks(bid_ticks: u64, offset_bps: u32) -> Result<u64, &'static str> {
    if bid_ticks == 0 {
        return Err("bid must be positive");
    }

    if !(1..=MAX_OFFSET_BPS).contains(&offset_bps) {
        return Err("offset must be between 1 and 50 basis points");
    }

    let numerator = u128::from(bid_ticks) * u128::from(offset_bps);

    let rounded = numerator.div_ceil(10_000);

    let ticks = u64::try_from(rounded)
        .map_err(|_| "passive offset exceeds tick range")?
        .max(MIN_OFFSET_TICKS);

    if ticks >= bid_ticks {
        return Err("passive offset would produce a nonpositive price");
    }

    Ok(ticks)
}

#[derive(Clone, Copy)]
enum Sizing {
    Lots(u64),
    Budget(PilotBudget),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn btc_offset_rounds_away_from_market() {
        // BTC/USD bid of 45256.06 with one-cent ticks.
        let bid_ticks = 4_525_606;

        let ticks = passive_offset_ticks(bid_ticks, 5).unwrap();

        assert_eq!(ticks, 2_263,);

        assert_eq!(bid_ticks - ticks, 4_523_343,);
    }

    #[test]
    fn small_relative_offsets_keep_minimum_ticks() {
        let ticks = passive_offset_ticks(1_000, 1).unwrap();

        assert_eq!(ticks, MIN_OFFSET_TICKS,);
    }

    #[test]
    fn invalid_basis_point_offsets_are_rejected() {
        assert!(passive_offset_ticks(4_000_000, 0,).is_err());

        assert!(passive_offset_ticks(4_000_000, 51,).is_err());
    }

    #[test]
    fn nonpositive_selected_prices_are_rejected() {
        assert!(passive_offset_ticks(0, 5,).is_err());

        assert!(passive_offset_ticks(5, 5,).is_err());
    }
}
