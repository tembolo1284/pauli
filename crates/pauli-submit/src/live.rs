//! Supervised Coinbase execution. Keep the lease through outcome persistence.
pub mod paths;
pub mod timing;
mod validation;

use std::io;
use std::path::Path;

use pauli_coinbase::PublicClient;
use pauli_coinbase::authenticated::ReadOnlyClient;
use serde_json::Value;

use crate::account_lock::PortfolioLease;
use crate::admission::check_new_attempt;
use crate::approval::ApprovedPlan;
use crate::execution::{ExecutionReceipt, SystemClock, execute_once};
use crate::final_checks::FinalValidator;
use crate::guard::claim_once;
use crate::plan::PlanMode;
use crate::trading::TradingSession;
use crate::transport::{HttpReply, SubmissionTransport, TransportFailure, TransportMode};
use crate::{SubmitError, failure, now_millis};
use validation::{LiveValidator, verify_scope};

pub use crate::trading::TradingKeyInfo;

pub fn check_trading_key(env_file: impl AsRef<Path>) -> Result<TradingKeyInfo, SubmitError> {
    let info = TradingSession::from_env_file(env_file.as_ref())?.permissions()?;
    let view = ReadOnlyClient::from_env_file(env_file.as_ref()).map_err(convert)?;
    let public = PublicClient::new().map_err(convert)?;
    let snapshot = view.collect_snapshot(&public, "BTC-USD").map_err(convert)?;
    if snapshot.permissions.portfolio_uuid != info.portfolio_uuid {
        return Err(failure(
            "read-only and trading keys target different portfolios",
        ));
    }
    Ok(info)
}

pub fn execute_budgeted_live_once(
    approved: ApprovedPlan,
    env: impl AsRef<Path>,
    claims: impl AsRef<Path>,
    locks: impl AsRef<Path>,
) -> Result<ExecutionReceipt, SubmitError> {
    execute_budgeted_live_once_reporting(approved, env, claims, locks, |_| Ok(()))
}

/// Reports the actual durable claim before starting the send sequence.
/// A reporting failure leaves the claim in place and stops execution.
pub fn execute_budgeted_live_once_reporting(
    approved: ApprovedPlan,
    env: impl AsRef<Path>,
    claims: impl AsRef<Path>,
    locks: impl AsRef<Path>,
    report: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<ExecutionReceipt, SubmitError> {
    execute_budgeted_live_once_guarded(approved, env, claims, locks, || Ok(()), report)
}

/// The additional session check can only veto an otherwise valid operation.
pub fn execute_budgeted_live_once_guarded(
    approved: ApprovedPlan,
    env: impl AsRef<Path>,
    claims: impl AsRef<Path>,
    locks: impl AsRef<Path>,
    check: impl FnMut() -> Result<(), String>,
    report: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<ExecutionReceipt, SubmitError> {
    if approved.cash_budget_cents().is_none() {
        return Err(failure(
            "budget-bound live execution requires an explicit cash cap",
        ));
    }
    let guard = std::cell::RefCell::new(check);
    run(
        approved,
        env.as_ref(),
        claims.as_ref(),
        locks.as_ref(),
        &|| (guard.borrow_mut())().map_err(failure),
        report,
    )
}

pub fn execute_live_once(
    approved: ApprovedPlan,
    env: impl AsRef<Path>,
    claims: impl AsRef<Path>,
    locks: impl AsRef<Path>,
) -> Result<ExecutionReceipt, SubmitError> {
    run(
        approved,
        env.as_ref(),
        claims.as_ref(),
        locks.as_ref(),
        &|| Ok(()),
        |_| Ok(()),
    )
}

type Guard<'a> = dyn Fn() -> Result<(), SubmitError> + 'a;

struct Guarded<'a, V> {
    inner: V,
    guard: &'a Guard<'a>,
}

impl<V: FinalValidator> FinalValidator for Guarded<'_, V> {
    fn check(
        &mut self,
        p: &ApprovedPlan,
        mode: TransportMode,
        now: u64,
    ) -> Result<(), SubmitError> {
        (self.guard)()?;
        self.inner.check(p, mode, now)?;
        (self.guard)()
    }
}

fn run(
    approved: ApprovedPlan,
    env: &Path,
    claims: &Path,
    locks: &Path,
    guard: &Guard<'_>,
    report: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<ExecutionReceipt, SubmitError> {
    let plan = approved.plan();
    if plan.mode() != PlanMode::SupervisedLive {
        return Err(failure("OfflineOnly plans cannot reach live execution"));
    }
    guard()?;
    approved.validate(now_millis()?)?;
    let (claims, locks) = if approved.cash_budget_cents().is_some() {
        paths::checked_paths(claims, locks)?
    } else {
        if !claims.is_dir() {
            return Err(failure("claim directory must already exist"));
        }
        (claims.to_owned(), locks.to_owned())
    };
    let lease = PortfolioLease::acquire(&locks, plan.portfolio_id())?;
    check_new_attempt(&claims, &lease, &approved)?;
    let session = TradingSession::from_env_file(env)?;
    verify_scope(&session, plan)?;
    let mut validator = Guarded {
        inner: LiveValidator::new(&session, env, &claims, &lease)?,
        guard,
    };
    validator.check(&approved, TransportMode::Live, now_millis()?)?;
    let mut transport = LiveTransport {
        session: &session,
        approved: approved.clone(),
        used: false,
        guard,
    };
    guard()?;
    let permit = claim_once(&claims, approved, now_millis()?)?;
    report(permit.attempt_path()).map_err(|_| {
        failure("claim saved but reporting failed; inspect state before any further action")
    })?;
    Ok(execute_once(
        permit,
        &mut transport,
        &mut validator,
        &mut SystemClock,
    ))
}

struct LiveTransport<'a> {
    guard: &'a Guard<'a>,
    session: &'a TradingSession,
    approved: ApprovedPlan,
    used: bool,
}

impl SubmissionTransport for LiveTransport<'_> {
    fn mode(&self) -> TransportMode {
        TransportMode::Live
    }

    fn submit_once(&mut self, payload: &Value) -> Result<HttpReply, TransportFailure> {
        if std::mem::replace(&mut self.used, true) {
            return Err(TransportFailure::Connection);
        }
        let now = now_millis().map_err(|_| TransportFailure::Connection)?;
        if self.approved.validate(now).is_err() || payload != self.approved.plan().payload() {
            return Err(TransportFailure::Connection);
        }
        (self.guard)().map_err(|_| TransportFailure::Connection)?;
        self.session.submit_order(payload)
    }
}

fn convert(error: impl std::fmt::Display) -> SubmitError {
    failure(error.to_string())
}
