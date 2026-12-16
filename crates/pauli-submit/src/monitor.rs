//! Historical monitoring of a persisted, accepted submission.
//!
//! Observations are cumulative evidence, not normalized executions.
//! The original send approval need not remain valid today.

use std::path::{Path, PathBuf};

use pauli_coinbase::reconciliation::order_lookup_path;
use pauli_intent::decimal::ExactDecimal;
use serde::Serialize;
use serde_json::{Value, json};

use crate::approval::ApprovedPlan;
use crate::inspection::{AttemptState, inspect_attempt};
use crate::plan::{HistoricalInstrument, PlanMode};
use crate::{SubmitError, failure, hash_value, read_json};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AcceptedClaim {
    #[serde(skip)]
    path: PathBuf,
    mode: PlanMode,
    plan_digest: String,
    accepted_at_ms: u64,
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
        let path = path.as_ref().canonicalize().map_err(convert)?;

        if inspect_attempt(&path)?.state != AttemptState::AcceptedRecorded {
            return Err(failure("monitor requires a persisted accepted submission"));
        }

        let claim = read_json(&path)?;
        let approved: ApprovedPlan = serde_json::from_value(claim["approved_plan"].clone())
            .map_err(|_| failure("invalid claimed approval"))?;
        let claimed_at = timestamp(&claim, "claimed_at_ms")?;
        approved.validate(claimed_at)?;
        let plan = approved.plan();

        let scope = hash_value(&json!([
            "coinbase-spot",
            plan.portfolio_id(),
            plan.client_order_id()
        ]))?;
        let filename = format!("{scope}.attempt.json");

        if path.file_name().and_then(|name| name.to_str()) != Some(filename.as_str()) {
            return Err(failure("claim filename does not match its scope"));
        }

        // Require the durable send-start marker in addition to acceptance.
        let started = read_json(&path.with_extension("started.json"))?;
        let started_at = timestamp(&started, "started_at_ms")?;
        if started["version"].as_u64() != Some(1)
            || started["plan_digest"].as_str() != Some(plan.digest())
            || started["client_order_id"].as_str() != Some(plan.client_order_id())
            || started_at < claimed_at
        {
            return Err(failure("invalid historical send marker"));
        }
        approved.validate(started_at)?;

        let outcome = read_json(&path.with_extension("outcome.json"))?;
        let detail = &outcome["outcome"];
        let accepted_at_ms = timestamp(&outcome, "recorded_at_ms")?;

        if outcome["version"].as_u64() != Some(1)
            || outcome["plan_digest"].as_str() != Some(plan.digest())
            || accepted_at_ms < started_at
            || detail["kind"].as_str() != Some("accepted")
            || detail["client_order_id"].as_str() != Some(plan.client_order_id())
            || detail["product_id"].as_str() != Some(plan.product_id())
            || detail["side"].as_str() != Some("BUY")
        {
            return Err(failure("invalid historical acceptance"));
        }

        let venue_order_id = string(detail, "venue_order_id")?;
        order_lookup_path(venue_order_id).map_err(convert)?;
        let limit = &plan.payload()["order_configuration"]["limit_limit_gtc"];

        Ok(Self {
            path,
            mode: plan.mode(),
            plan_digest: plan.digest().to_owned(),
            accepted_at_ms,
            portfolio_id: plan.portfolio_id().to_owned(),
            client_order_id: plan.client_order_id().to_owned(),
            venue_order_id: venue_order_id.to_owned(),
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

    pub fn accepted_at_ms(&self) -> u64 {
        self.accepted_at_ms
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
        "FILLED" => return Err(failure("FILLED has inconsistent cumulative size")),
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
