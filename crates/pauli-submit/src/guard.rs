//! Persistent one-send claims and send-start markers.
//!
//! Claims are never automatically removed.
//! A transport orchestration call consumes its SendPermit.

use std::fs;
use std::path::{Path, PathBuf};

use pauli_coinbase::submission::{SubmissionOutcome, UncertainReason};
use pauli_core::Side;
use serde_json::{Value, json};

use crate::approval::ApprovedPlan;
use crate::plan::PlanMode;
use crate::{SubmitError, failure, hash_value, write_new};

#[derive(Debug)]
pub struct SendPermit {
    approved: ApprovedPlan,
    attempt_path: PathBuf,
    claimed_at_ms: u64,
}

impl SendPermit {
    pub fn mode(&self) -> PlanMode {
        self.approved.plan().mode()
    }

    pub fn approved_plan(&self) -> &ApprovedPlan {
        &self.approved
    }

    pub fn attempt_path(&self) -> &Path {
        &self.attempt_path
    }

    /// Must complete successfully before a transport is invoked.
    pub(crate) fn mark_send_started(&self, now_ms: u64) -> Result<(), SubmitError> {
        self.approved.validate(now_ms)?;

        if now_ms < self.claimed_at_ms {
            return Err(failure("send timestamp precedes claim"));
        }

        write_new(
            &self.attempt_path.with_extension("started.json"),
            &json!({
                "version": 1,
                "plan_digest": self.approved.plan().digest(),
                "client_order_id": self.approved.plan().client_order_id(),
                "started_at_ms": now_ms
            }),
        )
    }

    pub fn record_outcome(
        self,
        outcome: SubmissionOutcome,
        now_ms: u64,
    ) -> Result<PathBuf, SubmitError> {
        let plan = self.approved.plan();

        let outcome = match outcome {
            SubmissionOutcome::Accepted(order)
                if order.client_order_id.as_str() != plan.client_order_id()
                    || order.product_id != plan.product_id()
                    || order.side != Side::Buy =>
            {
                SubmissionOutcome::Uncertain(UncertainReason::IdentityMismatch)
            }

            outcome => outcome,
        };

        let detail = match outcome {
            SubmissionOutcome::Accepted(order) => json!({
                "kind": "accepted",
                "venue_order_id": order.venue_order_id,
                "client_order_id": order.client_order_id.as_str(),
                "product_id": order.product_id,
                "side": "BUY"
            }),

            SubmissionOutcome::Declined(decline) => json!({
                "kind": "declined",
                "code": decline.code
            }),

            SubmissionOutcome::Uncertain(reason) => json!({
                "kind": "uncertain",
                "reason": format!("{reason:?}")
            }),
        };

        self.record_detail(detail, now_ms)
    }

    pub(crate) fn record_not_sent(self, reason: &str, now_ms: u64) -> Result<PathBuf, SubmitError> {
        self.record_detail(
            json!({
                "kind": "not_sent_this_run",
                "reason": reason
            }),
            now_ms,
        )
    }

    fn record_detail(self, detail: Value, now_ms: u64) -> Result<PathBuf, SubmitError> {
        if now_ms < self.claimed_at_ms {
            return Err(failure("outcome timestamp precedes claim"));
        }

        let path = self.attempt_path.with_extension("outcome.json");

        write_new(
            &path,
            &json!({
                "version": 1,
                "plan_digest": self.approved.plan().digest(),
                "recorded_at_ms": now_ms,
                "outcome": detail
            }),
        )?;

        Ok(path)
    }
}

pub fn claim_once(
    directory: impl AsRef<Path>,
    approved: ApprovedPlan,
    now_ms: u64,
) -> Result<SendPermit, SubmitError> {
    approved.validate(now_ms)?;

    let directory = directory.as_ref();

    if !directory.is_dir() {
        return Err(failure("claim directory must already exist"));
    }

    let plan = approved.plan();

    let scope = hash_value(&json!([
        "coinbase-spot",
        plan.portfolio_id(),
        plan.client_order_id()
    ]))?;

    let attempt_path = directory.join(format!("{scope}.attempt.json"));

    // A missing claim must not allow reuse when its siblings survive.
    for extension in [
        "started.json",
        "outcome.json",
        "cancel-intent.json",
        "cancel-outcome.json",
        "terminal",
        "completion.json",
        "resolution.json",
    ] {
        match fs::symlink_metadata(attempt_path.with_extension(extension)) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}

            Err(error) => {
                return Err(failure(format!("cannot inspect attempt sibling: {error}")));
            }

            Ok(_) => {
                return Err(failure("existing attempt sibling blocks a new claim"));
            }
        }
    }

    write_new(
        &attempt_path,
        &json!({
            "version": 1,
            "scope": scope,
            "claimed_at_ms": now_ms,
            "approved_plan": approved
        }),
    )?;

    fs::metadata(&attempt_path)
        .map_err(|error| failure(format!("cannot inspect attempt claim: {error}")))?;

    Ok(SendPermit {
        approved,
        attempt_path,
        claimed_at_ms: now_ms,
    })
}
