//! Read-only inspection of quiescent attempt files.
//!
//! Missing outcome evidence never authorizes another send.

use std::path::Path;

use serde_json::json;

use crate::approval::ApprovedPlan;
use crate::{SubmitError, failure, hash_value, read_json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttemptState {
    ClaimOnly,
    SendStartedOutcomeMissing,
    AcceptedRecorded,
    DeclineRecorded,
    UncertainRecorded,
    NotSentThisRunRecorded,
}

#[derive(Debug)]
pub struct AttemptInspection {
    pub state: AttemptState,
    pub client_order_id: String,
    pub plan_digest: String,
}

pub fn inspect_attempt(path: impl AsRef<Path>) -> Result<AttemptInspection, SubmitError> {
    let path = path.as_ref();
    let claim = read_json(path)?;

    if claim["version"].as_u64() != Some(1) {
        return Err(failure("unsupported attempt version"));
    }

    let claimed_at = claim["claimed_at_ms"]
        .as_u64()
        .ok_or_else(|| failure("missing claim timestamp"))?;

    let approved: ApprovedPlan = serde_json::from_value(claim["approved_plan"].clone())
        .map_err(|_| failure("invalid claimed approval"))?;

    // Historical inspection validates approval at claim time rather
    // than requiring that an old plan remain unexpired today.
    approved.validate(claimed_at)?;

    let plan = approved.plan();

    let scope = hash_value(&json!([
        "coinbase-spot",
        plan.portfolio_id(),
        plan.client_order_id()
    ]))?;

    if claim["scope"].as_str() != Some(scope.as_str()) {
        return Err(failure("attempt scope mismatch"));
    }

    let started_path = path.with_extension("started.json");
    let outcome_path = path.with_extension("outcome.json");

    let started = if started_path.try_exists().map_err(io_error)? {
        let value = read_json(&started_path)?;

        if value["version"].as_u64() != Some(1)
            || value["plan_digest"].as_str() != Some(plan.digest())
            || value["client_order_id"].as_str() != Some(plan.client_order_id())
            || value["started_at_ms"]
                .as_u64()
                .is_none_or(|time| time < claimed_at)
        {
            return Err(failure("invalid send-start record"));
        }

        true
    } else {
        false
    };

    let state = if outcome_path.try_exists().map_err(io_error)? {
        let value = read_json(&outcome_path)?;

        if value["version"].as_u64() != Some(1)
            || value["plan_digest"].as_str() != Some(plan.digest())
            || value["recorded_at_ms"]
                .as_u64()
                .is_none_or(|time| time < claimed_at)
        {
            return Err(failure("invalid outcome record"));
        }

        match value["outcome"]["kind"].as_str() {
            Some("accepted") => {
                if value["outcome"]["client_order_id"].as_str() != Some(plan.client_order_id())
                    || value["outcome"]["product_id"].as_str() != Some(plan.product_id())
                    || value["outcome"]["side"].as_str() != Some("BUY")
                {
                    return Err(failure("accepted outcome identity mismatch"));
                }

                AttemptState::AcceptedRecorded
            }
            Some("declined") => AttemptState::DeclineRecorded,
            Some("uncertain") => AttemptState::UncertainRecorded,
            Some("not_sent_this_run") => AttemptState::NotSentThisRunRecorded,
            _ => return Err(failure("unknown outcome record kind")),
        }
    } else if started {
        AttemptState::SendStartedOutcomeMissing
    } else {
        AttemptState::ClaimOnly
    };

    Ok(AttemptInspection {
        state,
        client_order_id: plan.client_order_id().to_owned(),
        plan_digest: plan.digest().to_owned(),
    })
}

fn io_error(error: std::io::Error) -> SubmitError {
    failure(format!("cannot inspect attempt files: {error}"))
}
