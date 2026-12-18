//! Read-only inspection of quiescent attempt files.
//! Missing outcome evidence never authorizes another send.

use std::fs;
use std::path::Path;

use serde::Serialize;
use serde_json::{Value, json};

use crate::approval::ApprovedPlan;
use crate::plan::PlanMode;
use crate::{SubmitError, failure, hash_value, read_json};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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
    pub portfolio_id: String,
    pub mode: PlanMode,
    pub claimed_at_ms: u64,
    pub started_at_ms: Option<u64>,
}

pub fn inspect_attempt(path: impl AsRef<Path>) -> Result<AttemptInspection, SubmitError> {
    let path = path.as_ref();

    let claim = regular_record(path)?.ok_or_else(|| failure("attempt claim is missing"))?;

    if claim["version"].as_u64() != Some(1) {
        return Err(failure("unsupported attempt version"));
    }

    let claimed_at = timestamp(&claim, "claimed_at_ms")?;

    let approved: ApprovedPlan = serde_json::from_value(claim["approved_plan"].clone())
        .map_err(|_| failure("invalid claimed approval"))?;

    // Validate the original approval at the historical claim time.
    approved.validate(claimed_at)?;

    let plan = approved.plan();

    let scope = hash_value(&json!([
        "coinbase-spot",
        plan.portfolio_id(),
        plan.client_order_id()
    ]))?;

    if claim["scope"].as_str() != Some(scope.as_str())
        || path.file_name().and_then(|name| name.to_str())
            != Some(format!("{scope}.attempt.json").as_str())
    {
        return Err(failure("attempt scope or filename mismatch"));
    }

    let started_at = if let Some(value) = regular_record(&path.with_extension("started.json"))? {
        let time = timestamp(&value, "started_at_ms")?;

        if value["version"].as_u64() != Some(1)
            || value["plan_digest"].as_str() != Some(plan.digest())
            || value["client_order_id"].as_str() != Some(plan.client_order_id())
            || time < claimed_at
        {
            return Err(failure("invalid send-start record"));
        }

        approved.validate(time)?;

        Some(time)
    } else {
        None
    };

    let state = if let Some(value) = regular_record(&path.with_extension("outcome.json"))? {
        let recorded_at = timestamp(&value, "recorded_at_ms")?;

        if value["version"].as_u64() != Some(1)
            || value["plan_digest"].as_str() != Some(plan.digest())
            || recorded_at < started_at.unwrap_or(claimed_at)
        {
            return Err(failure("invalid outcome record"));
        }

        let detail = &value["outcome"];

        match detail["kind"].as_str() {
            Some("accepted") => {
                if started_at.is_none()
                    || detail["client_order_id"].as_str() != Some(plan.client_order_id())
                    || detail["product_id"].as_str() != Some(plan.product_id())
                    || detail["side"].as_str() != Some("BUY")
                    || detail["venue_order_id"].as_str().is_none_or(str::is_empty)
                {
                    return Err(failure("invalid accepted outcome identity or send marker"));
                }

                AttemptState::AcceptedRecorded
            }

            Some("declined") => AttemptState::DeclineRecorded,

            Some("uncertain") => AttemptState::UncertainRecorded,

            Some("not_sent_this_run") => {
                if detail["reason"].as_str().is_none_or(str::is_empty) {
                    return Err(failure("missing no-send reason"));
                }

                AttemptState::NotSentThisRunRecorded
            }

            _ => {
                return Err(failure("unknown outcome record kind"));
            }
        }
    } else if started_at.is_some() {
        AttemptState::SendStartedOutcomeMissing
    } else {
        AttemptState::ClaimOnly
    };

    Ok(AttemptInspection {
        state,
        client_order_id: plan.client_order_id().to_owned(),
        plan_digest: plan.digest().to_owned(),
        portfolio_id: plan.portfolio_id().to_owned(),
        mode: plan.mode(),
        claimed_at_ms: claimed_at,
        started_at_ms: started_at,
    })
}

fn regular_record(path: &Path) -> Result<Option<Value>, SubmitError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() => read_json(path).map(Some),

        Ok(_) => Err(failure("attempt record is not a regular file")),

        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),

        Err(error) => Err(failure(format!("cannot inspect attempt record: {error}"))),
    }
}

fn timestamp(value: &Value, field: &str) -> Result<u64, SubmitError> {
    value[field]
        .as_u64()
        .ok_or_else(|| failure(format!("missing {field}")))
}
