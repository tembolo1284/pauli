//! Historical monitoring of a persisted, accepted submission.
//!
//! Observations are cumulative evidence, not normalized executions.
//! The original send approval need not remain valid today.

use std::path::{Path, PathBuf};

use pauli_coinbase::reconciliation::order_lookup_path;
use pauli_intent::decimal::ExactDecimal;
use serde::Serialize;
use serde_json::Value;

use crate::approval::ApprovedPlan;
use crate::inspection::{AttemptState, inspect_attempt};
use crate::plan::{HistoricalInstrument, PlanMode};
use crate::resolution::{recover_verified, resolution_exists};
use crate::{SubmitError, failure, read_json};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AcceptedClaim {
    #[serde(skip)]
    path: PathBuf,

    mode: PlanMode,
    plan_digest: String,
    accepted_at_ms: u64,

    #[serde(skip_serializing_if = "Option::is_none")]
    resolution_sha256: Option<String>,

    portfolio_id: String,
    client_order_id: String,
    venue_order_id: String,
    product_id: String,
    base_size: String,
    limit_price: String,

    // The plan digest already binds these units. Keep the serialized
    // target identity unchanged for existing evidence and cancellation files.
    #[serde(skip)]
    historical_instrument: Option<HistoricalInstrument>,
}

impl AcceptedClaim {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, SubmitError> {
        let inspection = inspect_attempt(path.as_ref())?;

        let path = path.as_ref().canonicalize().map_err(convert)?;

        let has_resolution = resolution_exists(&path)?;

        let (venue_order_id, accepted_at_ms, resolution_sha256) =
            if inspection.state == AttemptState::AcceptedRecorded && !has_resolution {
                let outcome = read_json(&path.with_extension("outcome.json"))?;

                (
                    string(&outcome["outcome"], "venue_order_id")?.to_owned(),
                    timestamp(&outcome, "recorded_at_ms")?,
                    None,
                )
            } else if has_resolution {
                let (identity, checksum) =
                    recover_verified(&path, &inspection.portfolio_id, inspection.mode)?;

                (
                    identity.venue_order_id,
                    identity.observed_at_ms,
                    Some(checksum),
                )
            } else {
                return Err(failure(
                    "monitor requires persisted acceptance or verified resolution",
                ));
            };

        let claim = read_json(&path)?;

        let approved: ApprovedPlan = serde_json::from_value(claim["approved_plan"].clone())
            .map_err(|_| failure("invalid claimed approval"))?;

        approved.validate(inspection.claimed_at_ms)?;

        let plan = approved.plan();

        if plan.digest() != inspection.plan_digest {
            return Err(failure("historical claim changed during monitoring load"));
        }

        order_lookup_path(&venue_order_id).map_err(convert)?;

        let limit = &plan.payload()["order_configuration"]["limit_limit_gtc"];

        Ok(Self {
            path,
            mode: plan.mode(),
            plan_digest: plan.digest().to_owned(),
            accepted_at_ms,
            resolution_sha256,
            portfolio_id: plan.portfolio_id().to_owned(),
            client_order_id: plan.client_order_id().to_owned(),
            venue_order_id,
            product_id: plan.product_id().to_owned(),
            base_size: string(limit, "base_size")?.to_owned(),
            limit_price: string(limit, "limit_price")?.to_owned(),
            historical_instrument: plan.historical_instrument()?,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn mode(&self) -> PlanMode {
        self.mode
    }

    pub fn portfolio_id(&self) -> &str {
        &self.portfolio_id
    }

    pub fn venue_order_id(&self) -> &str {
        &self.venue_order_id
    }

    /// For a recovered order, this is the completed identity observation time.
    pub fn accepted_at_ms(&self) -> u64 {
        self.accepted_at_ms
    }

    pub fn is_recovered(&self) -> bool {
        self.resolution_sha256.is_some()
    }

    pub fn client_order_id(&self) -> &str {
        &self.client_order_id
    }

    pub fn product_id(&self) -> &str {
        &self.product_id
    }

    pub fn base_size(&self) -> &str {
        &self.base_size
    }

    pub fn limit_price(&self) -> &str {
        &self.limit_price
    }

    pub fn historical_instrument(&self) -> Option<&HistoricalInstrument> {
        self.historical_instrument.as_ref()
    }

    pub fn confirmation_text(&self) -> String {
        format!(
            "CANCEL ONE ORDER {} {}",
            self.venue_order_id, self.plan_digest
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum OrderState {
    Working,
    PartiallyFilled,
    CancelPending,
    Filled,
    Cancelled,
    Expired,
    Failed,
    Unresolved,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Observation {
    pub state: OrderState,
    pub venue_status: String,
    pub filled_base_size: String,
    pub pending_cancel: bool,
}

impl Observation {
    pub fn can_cancel(&self) -> bool {
        !self.pending_cancel
            && matches!(
                self.state,
                OrderState::Working | OrderState::PartiallyFilled
            )
    }

    pub fn is_terminal(&self) -> bool {
        matches!(
            self.state,
            OrderState::Filled | OrderState::Cancelled | OrderState::Expired | OrderState::Failed
        )
    }
}

/// The supplied portfolio must come from the authenticated key's permissions.
/// Unknown or incomplete evidence fails closed for cancellation.
pub fn assess_order(
    claim: &AcceptedClaim,
    authenticated_portfolio: &str,
    response: &Value,
) -> Result<Observation, SubmitError> {
    let order = &response["order"];

    if response
        .get("proof_token_required")
        .is_some_and(|value| value.as_bool() != Some(false))
    {
        return Err(failure("additional authentication required"));
    }

    if authenticated_portfolio != claim.portfolio_id
        || order["retail_portfolio_id"].as_str() != Some(claim.portfolio_id.as_str())
        || order["order_id"].as_str() != Some(claim.venue_order_id.as_str())
        || order["client_order_id"].as_str() != Some(claim.client_order_id.as_str())
        || order["product_id"].as_str() != Some(claim.product_id.as_str())
        || order["side"].as_str() != Some("BUY")
        || order["product_type"].as_str() != Some("SPOT")
        || order["size_in_quote"].as_bool() != Some(false)
    {
        return Err(failure(
            "observed order identity, portfolio or units mismatch",
        ));
    }

    let limit = &order["order_configuration"]["limit_limit_gtc"];

    let requested = decimal(&claim.base_size)?;

    if decimal(string(limit, "base_size")?)? != requested
        || decimal(string(limit, "limit_price")?)? != decimal(&claim.limit_price)?
        || limit["post_only"].as_bool() != Some(true)
    {
        return Err(failure(
            "observed order configuration differs from saved claim",
        ));
    }

    let filled = decimal(string(order, "filled_size")?)?;

    if filled.compare(requested).map_err(convert)?.is_gt() {
        return Err(failure("cumulative filled size exceeds the approved order"));
    }

    let pending_cancel = order["pending_cancel"]
        .as_bool()
        .ok_or_else(|| failure("missing pending_cancel observation"))?;

    let status = string(order, "status")?;

    let state = match status {
        "FILLED" if filled == requested => OrderState::Filled,

        "FILLED" => {
            return Err(failure("FILLED has inconsistent cumulative size"));
        }

        "CANCELLED" | "CANCELED" => OrderState::Cancelled,

        "EXPIRED" => OrderState::Expired,

        "FAILED" => OrderState::Failed,

        "CANCEL_QUEUED" => OrderState::CancelPending,

        "OPEN" if pending_cancel => OrderState::CancelPending,

        "OPEN" if filled == requested => OrderState::Unresolved,

        "OPEN" if filled.is_zero() => OrderState::Working,

        "OPEN" => OrderState::PartiallyFilled,

        _ if pending_cancel => OrderState::CancelPending,

        _ => OrderState::Unresolved,
    };

    Ok(Observation {
        state,
        venue_status: status.to_owned(),
        filled_base_size: filled.to_string(),
        pending_cancel,
    })
}

/// Uses only the View-only credentials and GET requests.
#[cfg(feature = "live-trading")]
pub fn monitor_live(
    claim: &AcceptedClaim,
    env_file: impl AsRef<Path>,
) -> Result<Observation, SubmitError> {
    if claim.mode() != PlanMode::SupervisedLive {
        return Err(failure("OfflineOnly claim cannot reach Coinbase"));
    }

    let session = crate::trading::TradingSession::readonly_from_env_file(env_file.as_ref())?;

    observe_session(claim, &session)
}

#[cfg(feature = "live-trading")]
pub(crate) fn observe_session(
    claim: &AcceptedClaim,
    session: &crate::trading::TradingSession,
) -> Result<Observation, SubmitError> {
    let info = session.permissions()?;

    if info.portfolio_uuid != claim.portfolio_id() {
        return Err(failure("authenticated portfolio differs from claim"));
    }

    let response = session.lookup_order(claim.venue_order_id())?;

    assess_order(claim, &info.portfolio_uuid, &response)
}

fn timestamp(value: &Value, name: &str) -> Result<u64, SubmitError> {
    value[name]
        .as_u64()
        .ok_or_else(|| failure(format!("missing {name}")))
}

fn string<'a>(value: &'a Value, name: &str) -> Result<&'a str, SubmitError> {
    value[name]
        .as_str()
        .filter(|text| !text.is_empty())
        .ok_or_else(|| failure(format!("missing {name}")))
}

fn decimal(value: &str) -> Result<ExactDecimal, SubmitError> {
    ExactDecimal::parse(value).map_err(convert)
}

fn convert(error: impl std::fmt::Display) -> SubmitError {
    failure(error.to_string())
}
