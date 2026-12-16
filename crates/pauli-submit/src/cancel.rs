//! One supervised cancellation attempt per saved accepted claim.
//!
//! An acknowledgment is not proof of terminal order status.
//! A durable intent is retained even when the request was not sent.

use std::path::{Path, PathBuf};

use pauli_core::ClientOrderId;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::account_lock::PortfolioLease;
use crate::execution::Clock;
use crate::monitor::{AcceptedClaim, assess_order};
use crate::plan::PlanMode;
use crate::transport::{HttpReply, TransportFailure, TransportMode};
use crate::{SubmitError, failure, write_new};

const AUTHORIZATION_MS: u64 = 60_000;
const MAX_OBSERVATION_AGE_MS: u64 = 15_000;

#[derive(Debug)]
pub struct CancelApproval {
    target: AcceptedClaim,
    operator: String,
    confirmation: String,
    approved_at_ms: u64,
}

impl CancelApproval {
    pub fn approve(
        target: AcceptedClaim,
        operator: &str,
        confirmation: &str,
        now_ms: u64,
    ) -> Result<Self, SubmitError> {
        ClientOrderId::new(operator).map_err(|_| failure("invalid operator label"))?;
        if confirmation != target.confirmation_text() {
            return Err(failure(
                "cancellation confirmation does not match saved target",
            ));
        }

        Ok(Self {
            target,
            operator: operator.to_owned(),
            confirmation: confirmation.to_owned(),
            approved_at_ms: now_ms,
        })
    }

    fn validate(&self, now_ms: u64) -> Result<(), SubmitError> {
        if now_ms
            .checked_sub(self.approved_at_ms)
            .is_none_or(|age| age >= AUTHORIZATION_MS)
        {
            return Err(failure(
                "cancellation authorization expired or clock regressed",
            ));
        }
        Ok(())
    }

    pub fn target(&self) -> &AcceptedClaim {
        &self.target
    }
}

/// Transport implementations must return authenticated portfolio identity
/// and perform a fresh targeted lookup, then make at most one POST per call.
pub trait CancelTransport {
    fn mode(&self) -> TransportMode;

    fn observe(&mut self, target: &AcceptedClaim) -> Result<(String, Value), SubmitError>;

    fn cancel_once(&mut self, venue_order_id: &str) -> Result<HttpReply, TransportFailure>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum CancelUncertainty {
    Timeout,
    Connection,
    ResponseRead,
    HttpFailure,
    InvalidResponse,
    IdentityMismatch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum CancelOutcome {
    Acknowledged,
    Declined { reason: String },
    Uncertain(CancelUncertainty),
}

#[derive(Debug)]
pub struct CancelReceipt {
    pub outcome: CancelOutcome,
    pub outcome_record: Result<PathBuf, SubmitError>,
}

#[derive(Deserialize)]
struct WireReply {
    results: Vec<WireResult>,
    #[serde(default)]
    error: Option<Value>,
}

#[derive(Deserialize)]
struct WireResult {
    order_id: String,
    success: bool,
    #[serde(default)]
    failure_reason: String,
}

pub fn classify_cancel_reply(order_id: &str, reply: &HttpReply) -> CancelOutcome {
    use CancelOutcome::Uncertain;
    use CancelUncertainty::*;

    if reply.status != 200 {
        return Uncertain(HttpFailure);
    }

    if reply.body.len() > 65_536 {
        return Uncertain(InvalidResponse);
    }

    let Ok(response) = serde_json::from_slice::<WireReply>(&reply.body) else {
        return Uncertain(InvalidResponse);
    };

    let [result] = response.results.as_slice() else {
        return Uncertain(InvalidResponse);
    };

    if response.error.is_some() {
        return Uncertain(InvalidResponse);
    }

    if result.order_id != order_id {
        return Uncertain(IdentityMismatch);
    }

    if result.success {
        if !matches!(
            result.failure_reason.as_str(),
            "" | "UNKNOWN_CANCEL_FAILURE_REASON"
        ) {
            return Uncertain(InvalidResponse);
        }
        return CancelOutcome::Acknowledged;
    }

    if result.failure_reason.is_empty()
        || result.failure_reason.len() > 128
        || !result
            .failure_reason
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
    {
        return Uncertain(InvalidResponse);
    }

    CancelOutcome::Declined {
        reason: result.failure_reason.clone(),
    }
}

pub fn execute_cancel_once<T: CancelTransport, C: Clock>(
    approval: CancelApproval,
    lock_directory: impl AsRef<Path>,
    transport: &mut T,
    clock: &mut C,
) -> Result<CancelReceipt, SubmitError> {
    let target = approval.target();

    if !matches!(
        (target.mode(), transport.mode()),
        (PlanMode::OfflineOnly, TransportMode::Simulator)
            | (PlanMode::SupervisedLive, TransportMode::Live)
    ) {
        return Err(failure("claim and cancellation transport modes differ"));
    }

    approval.validate(clock.now_ms()?)?;
    let _lease = PortfolioLease::acquire(lock_directory, target.portfolio_id())?;

    // Reload inside the lease; a stale or relocated target is not authority.
    if AcceptedClaim::load(target.path())? != *target {
        return Err(failure("saved accepted claim changed"));
    }

    let intent_path = target.path().with_extension("cancel-intent.json");
    let outcome_path = target.path().with_extension("cancel-outcome.json");

    if intent_path.try_exists().map_err(convert)? || outcome_path.try_exists().map_err(convert)? {
        return Err(failure(
            "cancellation evidence already exists; monitor, do not retry",
        ));
    }

    let observed_from = clock.now_ms()?;
    approval.validate(observed_from)?;
    let (portfolio, response) = transport.observe(target)?;
    let observation = assess_order(target, &portfolio, &response)?;

    if !observation.can_cancel() {
        return Err(failure(
            "order is not observed as cancellable; monitor instead",
        ));
    }

    let intent_at = clock.now_ms()?;
    approval.validate(intent_at)?;
    check_age(observed_from, intent_at)?;

    let intent = json!({
        "version": 1,
        "target": target,
        "operator": approval.operator,
        "confirmation": approval.confirmation,
        "approved_at_ms": approval.approved_at_ms,
        "intent_at_ms": intent_at,
        "lookup_started_at_ms": observed_from,
        "observation": observation,
        "request": {"order_ids": [target.venue_order_id()]}
    });

    // create_new + fsync of file and parent directory precede the POST.
    // No removal or retry, even after a failed synchronization.
    write_new(&intent_path, &intent)?;

    let before_send = clock.now_ms()?;
    approval.validate(before_send)?;
    check_age(observed_from, before_send)?;
    if before_send < intent_at {
        return Err(failure(
            "clock regressed after intent persistence; no request sent",
        ));
    }

    let outcome = match transport.cancel_once(target.venue_order_id()) {
        Ok(reply) => classify_cancel_reply(target.venue_order_id(), &reply),
        Err(error) => CancelOutcome::Uncertain(match error {
            TransportFailure::Timeout => CancelUncertainty::Timeout,
            TransportFailure::Connection => CancelUncertainty::Connection,
            TransportFailure::ResponseRead => CancelUncertainty::ResponseRead,
        }),
    };

    // Never replace a classified venue result with a storage error.
    let outcome_record = (|| {
        let recorded_at_ms = clock.now_ms()?;
        if recorded_at_ms < before_send {
            return Err(failure("outcome clock regressed"));
        }
        write_new(
            &outcome_path,
            &json!({
                "version": 1,
                "target": target,
                "intent_sha256": crate::hash_value(&intent)?,
                "recorded_at_ms": recorded_at_ms,
                "outcome": outcome
            }),
        )?;
        Ok(outcome_path)
    })();

    Ok(CancelReceipt {
        outcome,
        outcome_record,
    })
}

fn check_age(start: u64, now: u64) -> Result<(), SubmitError> {
    if now
        .checked_sub(start)
        .is_none_or(|age| age > MAX_OBSERVATION_AGE_MS)
    {
        return Err(failure(
            "cancellation observation became stale or clock regressed",
        ));
    }
    Ok(())
}

fn convert(error: impl std::fmt::Display) -> SubmitError {
    failure(error.to_string())
}

/// May send a real, single-order cancellation request.
#[cfg(feature = "live-trading")]
pub fn cancel_live_once(
    approval: CancelApproval,
    env_file: impl AsRef<Path>,
    lock_directory: impl AsRef<Path>,
) -> Result<CancelReceipt, SubmitError> {
    if approval.target().mode() != PlanMode::SupervisedLive {
        return Err(failure("OfflineOnly claim cannot reach Coinbase"));
    }

    approval.validate(crate::now_millis()?)?;

    let mut transport = LiveCancel {
        readonly: crate::trading::TradingSession::readonly_from_env_file(env_file.as_ref())?,
        trading: crate::trading::TradingSession::from_env_file(env_file.as_ref())?,
    };

    execute_cancel_once(
        approval,
        lock_directory,
        &mut transport,
        &mut crate::execution::SystemClock,
    )
}

#[cfg(feature = "live-trading")]
struct LiveCancel {
    readonly: crate::trading::TradingSession,
    trading: crate::trading::TradingSession,
}

#[cfg(feature = "live-trading")]
impl CancelTransport for LiveCancel {
    fn mode(&self) -> TransportMode {
        TransportMode::Live
    }

    fn observe(&mut self, target: &AcceptedClaim) -> Result<(String, Value), SubmitError> {
        let readonly = self.readonly.permissions()?;
        let trading = self.trading.permissions()?;

        if readonly.portfolio_uuid != target.portfolio_id()
            || trading.portfolio_uuid != target.portfolio_id()
        {
            return Err(failure(
                "read-only, trading and claim portfolios must match",
            ));
        }

        let response = self.trading.lookup_order(target.venue_order_id())?;
        Ok((trading.portfolio_uuid, response))
    }

    fn cancel_once(&mut self, venue_order_id: &str) -> Result<HttpReply, TransportFailure> {
        self.trading.cancel_order(venue_order_id)
    }
}
