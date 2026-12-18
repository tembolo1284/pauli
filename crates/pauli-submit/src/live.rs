//! Supervised live entry point.
//!
//! Uses separate read-only and trading keys for the same portfolio.
//! Holds a cooperative portfolio lock through outcome persistence.
//!
//! The pilot refuses other unresolved local attempts and existing open
//! destination orders. Verified completion permits a distinct fresh claim.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use pauli_coinbase::PublicClient;
use pauli_coinbase::authenticated::{
    PreviewRequest, ReadOnlyClient,
};
use pauli_intent::collection::collect_context;
use pauli_intent::decimal::ExactDecimal;
use serde_json::Value;

use crate::account_lock::PortfolioLease;
use crate::admission::{
    check_claimed_attempt, check_new_attempt,
};
use crate::approval::ApprovedPlan;
use crate::execution::{
    ExecutionReceipt, SystemClock, execute_once,
};
use crate::final_checks::{
    FinalPolicy, FinalSnapshot, FinalValidator, SnapshotValidator,
};
use crate::guard::claim_once;
use crate::inspection::AttemptState;
use crate::plan::PlanMode;
use crate::trading::TradingSession;
use crate::transport::{
    HttpReply, SubmissionTransport, TransportFailure, TransportMode,
};
use crate::{SubmitError, failure, now_millis};

pub use crate::trading::TradingKeyInfo;

/// Read-only verification of both keys and their portfolio agreement.
pub fn check_trading_key(
    env_file: impl AsRef<Path>,
) -> Result<TradingKeyInfo, SubmitError> {
    let trading =
        TradingSession::from_env_file(env_file.as_ref())?;

    let info = trading.permissions()?;

    let readonly =
        ReadOnlyClient::from_env_file(env_file.as_ref())
            .map_err(convert)?;

    let public = PublicClient::new().map_err(convert)?;

    let snapshot = readonly
        .collect_snapshot(&public, "BTC-USD")
        .map_err(convert)?;

    if snapshot.permissions.portfolio_uuid != info.portfolio_uuid {
        return Err(failure(
            "read-only and trading keys target different portfolios",
        ));
    }

    Ok(info)
}

/// This function can place a real order.
///
/// It requires an unexpired SupervisedLive approval and persistent
/// claim/lock directories. Do not call it for read-only testing.
pub fn execute_live_once(
    approved: ApprovedPlan,
    env_file: impl AsRef<Path>,
    claim_directory: impl AsRef<Path>,
    lock_directory: impl AsRef<Path>,
) -> Result<ExecutionReceipt, SubmitError> {
    if approved.plan().mode() != PlanMode::SupervisedLive {
        return Err(failure(
            "OfflineOnly plans cannot reach live execution",
        ));
    }

    approved.validate(now_millis()?)?;

    let claim_directory = claim_directory.as_ref();

    if !claim_directory.is_dir() {
        return Err(failure(
            "claim directory must already exist",
        ));
    }

    let lease = PortfolioLease::acquire(
        lock_directory,
        approved.plan().portfolio_id(),
    )?;

    check_new_attempt(claim_directory, &lease, &approved)?;

    let session = Arc::new(
        TradingSession::from_env_file(env_file.as_ref())?,
    );

    let info = session.permissions()?;

    if info.portfolio_uuid != approved.plan().portfolio_id() {
        return Err(failure(
            "trading key portfolio differs from approved plan",
        ));
    }

    session.ensure_no_open_orders()?;

    let readonly =
        ReadOnlyClient::from_env_file(env_file.as_ref())
            .map_err(convert)?;

    let public = PublicClient::new().map_err(convert)?;

    let mut validator = LiveValidator {
        trading: Arc::clone(&session),
        readonly,
        public,
        claim_directory: claim_directory.to_owned(),
        lease: &lease,
        phase: ValidationPhase::BeforeClaim,
    };

    // Check before consuming the client ID claim, then the executor
    // checks again after claiming and synchronizing the send marker.
    validator.check(
        &approved,
        TransportMode::Live,
        now_millis()?,
    )?;

    let mut transport = LiveTransport {
        session,
        approved: approved.clone(),
        used: false,
    };

    let permit = claim_once(
        claim_directory,
        approved,
        now_millis()?,
    )?;

    Ok(execute_once(
        permit,
        &mut transport,
        &mut validator,
        &mut SystemClock,
    ))
}

#[derive(Clone, Copy)]
enum ValidationPhase {
    BeforeClaim,
    Claimed,
    Started,
    Complete,
}

struct LiveValidator<'a> {
    trading: Arc<TradingSession>,
    readonly: ReadOnlyClient,
    public: PublicClient,
    claim_directory: PathBuf,
    lease: &'a PortfolioLease,
    phase: ValidationPhase,
}

impl FinalValidator for LiveValidator<'_> {
    fn check(
        &mut self,
        approved: &ApprovedPlan,
        mode: TransportMode,
        _now_ms: u64,
    ) -> Result<(), SubmitError> {
        if mode != TransportMode::Live {
            return Err(failure(
                "live validator requires live transport",
            ));
        }

        approved.validate(now_millis()?)?;

        match self.phase {
            ValidationPhase::BeforeClaim => {
                check_new_attempt(
                    &self.claim_directory,
                    self.lease,
                    approved,
                )?
            }

            ValidationPhase::Claimed => {
                check_claimed_attempt(
                    &self.claim_directory,
                    self.lease,
                    approved,
                    AttemptState::ClaimOnly,
                )?
            }

            ValidationPhase::Started => {
                check_claimed_attempt(
                    &self.claim_directory,
                    self.lease,
                    approved,
                    AttemptState::SendStartedOutcomeMissing,
                )?
            }

            ValidationPhase::Complete => {
                return Err(failure(
                    "live validation already completed",
                ));
            }
        }

        let info = self.trading.permissions()?;

        if info.portfolio_uuid != approved.plan().portfolio_id() {
            return Err(failure("trading portfolio changed"));
        }

        self.trading.ensure_no_open_orders()?;

        let mut collected = collect_context(
            &self.public,
            &self.readonly,
            approved.plan().product_id(),
        )
        .map_err(convert)?;

        if collected.context.binding.portfolio_id
            != info.portfolio_uuid
        {
            return Err(failure(
                "read-only and trading portfolio scopes differ",
            ));
        }

        // The read-only collection proved its own scope. Trade
        // permission comes from the separately authenticated trading key.
        collected.context.binding.can_trade = info.can_trade;

        collected.context.binding.can_transfer =
            info.can_transfer;

        let request = PreviewRequest::from_order_payload(
            approved.plan().payload().clone(),
        )
        .map_err(convert)?;

        let preview = self
            .readonly
            .preview_order(&request)
            .map_err(convert)?;

        if !preview.has_clean_preview() {
            return Err(failure(
                "fresh venue preview is not clean",
            ));
        }

        let limit = &approved.plan().payload()
            ["order_configuration"]["limit_limit_gtc"];

        let quantity = decimal_string(&limit["base_size"])?;

        let price = decimal_string(&limit["limit_price"])?;

        let notional = quantity
            .checked_mul(price)
            .map_err(convert)?;

        let allowed_fee = notional
            .checked_mul(
                ExactDecimal::parse("0.01").map_err(convert)?,
            )
            .map_err(convert)?;

        let commission = ExactDecimal::parse(
            preview
                .commission_total
                .as_deref()
                .filter(|value| !value.is_empty())
                .ok_or_else(|| {
                    failure(
                        "fresh commission estimate is unavailable",
                    )
                })?,
        )
        .map_err(convert)?;

        if commission
            .compare(allowed_fee)
            .map_err(convert)?
            == Ordering::Greater
        {
            return Err(failure(
                "fresh commission estimate exceeds 1% reserve policy",
            ));
        }

        let book = self
            .public
            .get_top_of_book(approved.plan().product_id())
            .map_err(convert)?;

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

        validator.check(
            approved,
            mode,
            now_millis()?,
        )?;

        approved.validate(now_millis()?)?;

        self.phase = match self.phase {
            ValidationPhase::BeforeClaim => {
                ValidationPhase::Claimed
            }

            ValidationPhase::Claimed => {
                ValidationPhase::Started
            }

            ValidationPhase::Started => {
                ValidationPhase::Complete
            }

            ValidationPhase::Complete => {
                return Err(failure(
                    "live validation already completed",
                ));
            }
        };

        Ok(())
    }
}

struct LiveTransport {
    session: Arc<TradingSession>,
    approved: ApprovedPlan,
    used: bool,
}

impl SubmissionTransport for LiveTransport {
    fn mode(&self) -> TransportMode {
        TransportMode::Live
    }

    fn submit_once(
        &mut self,
        payload: &Value,
    ) -> Result<HttpReply, TransportFailure> {
        if self.used {
            return Err(TransportFailure::Connection);
        }

        self.used = true;

        let now = now_millis()
            .map_err(|_| TransportFailure::Connection)?;

        if self.approved.validate(now).is_err()
            || payload != self.approved.plan().payload()
        {
            return Err(TransportFailure::Connection);
        }

        self.session.submit_order(payload)
    }
}

fn decimal_string(
    value: &Value,
) -> Result<ExactDecimal, SubmitError> {
    ExactDecimal::parse(
        value
            .as_str()
            .ok_or_else(|| failure("missing order decimal"))?,
    )
    .map_err(convert)
}

fn convert(
    error: impl std::fmt::Display,
) -> SubmitError {
    failure(error.to_string())
}
