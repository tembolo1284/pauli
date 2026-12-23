//! View-only rehearsal and shared final market policy.

use std::path::Path;
use std::time::Instant;

use pauli_coinbase::PublicClient;
use pauli_coinbase::authenticated::{PreviewRequest, ReadOnlyClient};
use pauli_coinbase::book::TopOfBook;
use pauli_core::instrument::InstrumentSpec;
use pauli_core::{PriceTicks, Side};
use pauli_intent::collection::collect_context;
use pauli_intent::market::{MarketPolicy, check_post_only_limit};
use serde::Serialize;

use crate::account_lock::PortfolioLease;
use crate::approval::ApprovedPlan;
use crate::final_checks::{FinalPolicy, FinalSnapshot, FinalValidator, SnapshotValidator};
use crate::live::paths::checked_paths;
use crate::pilot::{PilotCost, PilotReview};
use crate::plan::PlanDraft;
use crate::trading::TradingSession;
use crate::transport::TransportMode;
use crate::{SubmitError, failure, now_millis};

pub(crate) const FINAL_POLICY: FinalPolicy = FinalPolicy {
    max_snapshot_age_ms: 15_000,
    max_book_age_ms: 5_000,
    fee_buffer_basis_points: 100,
};

pub fn check_pilot_book(
    plan: &PlanDraft,
    spec: &InstrumentSpec,
    book: &TopOfBook,
    now: u64,
) -> Result<(), SubmitError> {
    plan.validate(now)?;

    let units = plan
        .historical_instrument()?
        .ok_or_else(|| failure("missing historical execution units"))?;

    if book.product_id != plan.product_id() {
        return Err(failure("book differs from approved product"));
    }

    check_post_only_limit(
        spec,
        book,
        Side::Buy,
        PriceTicks::new(units.price_ticks).map_err(convert)?,
        now,
        MarketPolicy {
            max_quote_age_ms: FINAL_POLICY.max_book_age_ms,
            max_round_trip_ms: 10_000,
            max_future_skew_ms: 2_000,
            max_spread_basis_points: 100,
        },
    )
    .map_err(convert)
}

#[derive(Debug, Serialize)]
pub struct PilotRehearsal {
    pub mode: &'static str,
    pub product_id: String,
    pub client_order_id: String,
    pub checked_at_ms: u64,
    pub available_usd: String,
    pub cost: PilotCost,
    pub view_only: bool,
    pub local_admission_clear: bool,
    pub no_open_orders_observed: bool,
    pub submission_requests: u32,
    pub cancellation_requests: u32,
    pub order_claim_created: bool,
}

pub fn rehearse(
    review: &PilotReview,
    env_file: impl AsRef<Path>,
    claim_directory: impl AsRef<Path>,
    lock_directory: impl AsRef<Path>,
) -> Result<PilotRehearsal, SubmitError> {
    let start = Instant::now();

    review.validate(now_millis()?)?;

    let plan = review.plan();

    let (claims, locks) = checked_paths(claim_directory.as_ref(), lock_directory.as_ref())?;

    let lease = PortfolioLease::acquire(locks, plan.portfolio_id())?;

    review.check_local_admission(&claims, &lease, now_millis()?)?;

    let env = env_file.as_ref();

    let history = TradingSession::readonly_from_env_file(env)?;

    let scan = || {
        if history.permissions()?.portfolio_uuid != plan.portfolio_id() {
            return Err(failure(
                "View-only portfolio differs from reviewed portfolio",
            ));
        }

        history.check_new_order_history(plan.client_order_id())
    };

    scan()?;

    let admission = start.elapsed();

    let view = ReadOnlyClient::from_env_file(env).map_err(convert)?;

    let public = PublicClient::new().map_err(convert)?;

    let data = collect_context(&public, &view, plan.product_id()).map_err(convert)?;

    let binding = &data.context.binding;

    if binding.portfolio_id != plan.portfolio_id()
        || !binding.can_view
        || binding.can_trade
        || binding.can_transfer
    {
        return Err(failure("read-only portfolio or permission mismatch"));
    }

    let request = PreviewRequest::from_order_payload(plan.payload().clone()).map_err(convert)?;

    let cost = review.check_preview(&view.preview_order(&request).map_err(convert)?)?;

    let preview = start.elapsed();

    scan()?;

    let book = public.get_top_of_book(plan.product_id()).map_err(convert)?;

    check_pilot_book(plan, &data.instrument, &book, now_millis()?)?;

    let offline = ApprovedPlan::approve(
        plan.clone(),
        "pilot-rehearsal",
        &plan.confirmation_text(),
        now_millis()?,
    )?;

    let mut validator = SnapshotValidator {
        snapshot: FinalSnapshot {
            context: data.context,
            book,
        },
        policy: FINAL_POLICY,
    };

    validator.check(&offline, TransportMode::Simulator, now_millis()?)?;

    let available_usd = validator
        .snapshot
        .context
        .balances
        .iter()
        .find(|b| b.currency == "USD")
        .ok_or_else(|| failure("missing USD balance"))?
        .available
        .clone();

    cost.check_available(&available_usd)?;

    review.check_local_admission(&claims, &lease, now_millis()?)?;

    let checked_at_ms = now_millis()?;

    review.validate(checked_at_ms)?;

    validator.check(&offline, TransportMode::Simulator, checked_at_ms)?;

    let total = start.elapsed();

    eprintln!(
        "Rehearsal ms: admission={} snapshot_preview={} final={} total={} review_remaining={}",
        admission.as_millis(),
        (preview - admission).as_millis(),
        (total - preview).as_millis(),
        total.as_millis(),
        plan.expires_at_ms().saturating_sub(checked_at_ms)
    );

    Ok(PilotRehearsal {
        mode: "coinbase-read-only-rehearsal",
        product_id: plan.product_id().to_owned(),
        client_order_id: plan.client_order_id().to_owned(),
        checked_at_ms,
        available_usd,
        cost,
        view_only: true,
        local_admission_clear: true,
        no_open_orders_observed: true,
        submission_requests: 0,
        cancellation_requests: 0,
        order_claim_created: false,
    })
}

fn convert(error: impl std::fmt::Display) -> SubmitError {
    failure(error.to_string())
}
