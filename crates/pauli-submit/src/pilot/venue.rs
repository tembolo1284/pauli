//! Read-only rehearsal against the actual Coinbase venue.
//!
//! No submission transport is constructed.
//! No order or cancellation claim is created.

use std::fs;
use std::path::{Path, PathBuf};

use pauli_coinbase::PublicClient;
use pauli_coinbase::authenticated::{PreviewRequest, ReadOnlyClient};
use pauli_core::{PriceTicks, Side};
use pauli_intent::collection::collect_context;
use pauli_intent::market::{MarketPolicy, check_post_only_limit};
use serde::Serialize;

use crate::account_lock::PortfolioLease;
use crate::approval::ApprovedPlan;
use crate::final_checks::{FinalPolicy, FinalSnapshot, FinalValidator, SnapshotValidator};
use crate::pilot::{PilotCost, PilotReview};
use crate::trading::TradingSession;
use crate::transport::TransportMode;
use crate::{SubmitError, failure, now_millis};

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
    // Invalid or expired evidence must fail before credentials
    // are loaded or network connections are opened.
    review.validate(now_millis()?)?;

    let claim_directory = existing_directory(claim_directory.as_ref(), "claim directory")?;

    let lock_directory = existing_directory(lock_directory.as_ref(), "lock directory")?;

    if claim_directory == lock_directory {
        return Err(failure("claim and lock directories must be distinct"));
    }

    let lease = PortfolioLease::acquire(&lock_directory, review.plan().portfolio_id())?;

    review.check_local_admission(&claim_directory, &lease, now_millis()?)?;

    let env_file = env_file.as_ref();

    // This restricted session uses the View-only credential
    // variables and disables its order-management POST path.
    let history = TradingSession::readonly_from_env_file(env_file)?;

    let permission = history.permissions()?;

    if permission.portfolio_uuid != review.plan().portfolio_id() {
        return Err(failure(
            "View-only key portfolio differs from reviewed portfolio",
        ));
    }

    history.ensure_no_open_orders()?;

    let readonly = ReadOnlyClient::from_env_file(env_file).map_err(convert)?;

    let public = PublicClient::new().map_err(convert)?;

    let collected =
        collect_context(&public, &readonly, review.plan().product_id()).map_err(convert)?;

    if collected.context.binding.portfolio_id != review.plan().portfolio_id()
        || !collected.context.binding.can_view
        || collected.context.binding.can_trade
        || collected.context.binding.can_transfer
    {
        return Err(failure("read-only portfolio or permission mismatch"));
    }

    // Preview the unchanged, previously reviewed payload.
    let request =
        PreviewRequest::from_order_payload(review.plan().payload().clone()).map_err(convert)?;

    let preview = readonly.preview_order(&request).map_err(convert)?;

    let cost = review.check_preview(&preview)?;

    let latest_permission = history.permissions()?;

    if latest_permission.portfolio_uuid != review.plan().portfolio_id() {
        return Err(failure("portfolio scope changed during rehearsal"));
    }

    history.ensure_no_open_orders()?;

    let book = public
        .get_top_of_book(review.plan().product_id())
        .map_err(convert)?;

    let units = review
        .plan()
        .historical_instrument()?
        .ok_or_else(|| failure("pilot review lacks historical execution units"))?;

    let price = PriceTicks::new(units.price_ticks).map_err(convert)?;

    check_post_only_limit(
        &collected.instrument,
        &book,
        Side::Buy,
        price,
        now_millis()?,
        MarketPolicy {
            max_quote_age_ms: 5_000,
            max_round_trip_ms: 10_000,
            max_future_skew_ms: 2_000,
            max_spread_basis_points: 100,
        },
    )
    .map_err(convert)?;

    // The existing snapshot validator accepts ApprovedPlan.
    // Construct an in-memory OfflineOnly test authorization.
    // It is never saved and is never eligible for live submission.
    let offline_approval = ApprovedPlan::approve(
        review.plan().clone(),
        "pilot-rehearsal",
        &review.plan().confirmation_text(),
        now_millis()?,
    )?;

    let mut validator = SnapshotValidator {
        snapshot: FinalSnapshot {
            context: collected.context,
            book,
        },
        policy: FinalPolicy {
            max_snapshot_age_ms: 15_000,
            max_book_age_ms: 5_000,
            fee_buffer_basis_points: 100,
        },
    };

    validator.check(&offline_approval, TransportMode::Simulator, now_millis()?)?;

    let available = validator
        .snapshot
        .context
        .balances
        .iter()
        .find(|balance| balance.currency == "USD")
        .ok_or_else(|| failure("missing USD balance"))?
        .available
        .clone();

    cost.check_available(&available)?;

    // Recheck admission while retaining portfolio ownership.
    review.check_local_admission(&claim_directory, &lease, now_millis()?)?;

    let checked_at_ms = now_millis()?;

    review.validate(checked_at_ms)?;

    validator.check(&offline_approval, TransportMode::Simulator, checked_at_ms)?;

    Ok(PilotRehearsal {
        mode: "coinbase-read-only-rehearsal",
        product_id: review.plan().product_id().to_owned(),
        client_order_id: review.plan().client_order_id().to_owned(),
        checked_at_ms,
        available_usd: available,
        cost,
        view_only: true,
        local_admission_clear: true,
        no_open_orders_observed: true,
        submission_requests: 0,
        cancellation_requests: 0,
        order_claim_created: false,
    })
}

fn existing_directory(path: &Path, label: &str) -> Result<PathBuf, SubmitError> {
    let metadata =
        fs::symlink_metadata(path).map_err(|_| failure(format!("{label} must already exist")))?;

    if !metadata.file_type().is_dir() {
        return Err(failure(format!("{label} must be a regular directory",)));
    }

    fs::canonicalize(path).map_err(convert)
}

fn convert(error: impl std::fmt::Display) -> SubmitError {
    failure(error.to_string())
}
