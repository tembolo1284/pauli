//! Positive identity recovery for an uncertain submission.
//!
//! A resolution does not replace the original outcome, establish a fill,
//! release portfolio admission or authorize another send. Live observations
//! are collected exclusively through the View-only client.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use pauli_coinbase::history::{HistoricalOrder, History};
use pauli_coinbase::reconciliation::order_lookup_path;
use pauli_intent::decimal::ExactDecimal;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::account_lock::PortfolioLease;
use crate::approval::ApprovedPlan;
use crate::inspection::{AttemptState, inspect_attempt};
use crate::plan::PlanMode;
use crate::{SubmitError, failure, hash_value, read_json, write_new};

const MAX_PAGES: usize = 100;
const MAX_ORDERS: usize = 10_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrderPage {
    pub requested_cursor: Option<String>,
    pub response: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolutionEvidence {
    pub portfolio_id: String,
    pub started_at_ms: u64,
    pub finished_at_ms: u64,
    pub pages: Vec<OrderPage>,
    pub lookup: Value,
}

/// Backwards-compatible name for the fictional evidence input.
pub type OfflineResolutionEvidence = ResolutionEvidence;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedIdentity {
    pub plan_digest: String,
    pub portfolio_id: String,
    pub client_order_id: String,
    pub product_id: String,
    pub venue_order_id: String,
    pub observed_at_ms: u64,
}

pub fn resolution_path(attempt: impl AsRef<Path>) -> PathBuf {
    attempt.as_ref().with_extension("resolution.json")
}

/// Evaluate fictional evidence under the portfolio lease and publish once.
pub fn record_offline_resolution(
    attempt: impl AsRef<Path>,
    lease: &PortfolioLease,
    evidence: &OfflineResolutionEvidence,
) -> Result<ResolvedIdentity, SubmitError> {
    let attempt = attempt.as_ref();

    let original = Original::load(attempt, lease.portfolio_id(), PlanMode::OfflineOnly)?;

    publish(attempt, &original, evidence)
}

pub fn recover_offline_resolution(
    attempt: impl AsRef<Path>,
    lease: &PortfolioLease,
) -> Result<ResolvedIdentity, SubmitError> {
    let (identity, _) = recover_verified(
        attempt.as_ref(),
        lease.portfolio_id(),
        PlanMode::OfflineOnly,
    )?;

    Ok(identity)
}

/// Check an immutable saved resolution in either mode, without the network.
/// Hold the portfolio lease for admission or any later side effect.
pub fn recover_resolution(
    attempt: impl AsRef<Path>,
    lease: &PortfolioLease,
) -> Result<ResolvedIdentity, SubmitError> {
    let attempt = attempt.as_ref();
    let mode = inspect_attempt(attempt)?.mode;

    recover_verified(attempt, lease.portfolio_id(), mode).map(|(identity, _)| identity)
}

pub(crate) fn recover_verified(
    attempt: &Path,
    portfolio: &str,
    mode: PlanMode,
) -> Result<(ResolvedIdentity, String), SubmitError> {
    let original = Original::load(attempt, portfolio, mode)?;
    let saved = regular(&resolution_path(attempt))?;

    let evidence: ResolutionEvidence =
        serde_json::from_value(saved["body"]["evidence"].clone()).map_err(convert)?;

    let (expected, identity) = reconstruct(&original, &evidence)?;

    if saved != expected {
        return Err(failure(
            "resolution record differs from reconstructed evidence",
        ));
    }

    Ok((identity, hash_value(&saved)?))
}

pub(crate) fn resolution_exists(attempt: &Path) -> Result<bool, SubmitError> {
    match fs::symlink_metadata(resolution_path(attempt)) {
        Ok(metadata) if metadata.file_type().is_file() => Ok(true),
        Ok(_) => Err(failure("resolution record is not a regular file")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(convert(error)),
    }
}

struct Original {
    approved: ApprovedPlan,
    state: AttemptState,
    earliest: u64,
    claim_hash: String,
    marker_hash: String,
    outcome_hash: Option<String>,
}

impl Original {
    fn load(attempt: &Path, portfolio: &str, mode: PlanMode) -> Result<Self, SubmitError> {
        let inspection = inspect_attempt(attempt)?;

        if inspection.mode != mode || inspection.portfolio_id != portfolio {
            return Err(failure("resolution mode or portfolio mismatch"));
        }

        if !matches!(
            inspection.state,
            AttemptState::SendStartedOutcomeMissing | AttemptState::UncertainRecorded
        ) {
            return Err(failure(
                "attempt is not eligible for uncertain identity recovery",
            ));
        }

        let started_at = inspection
            .started_at_ms
            .ok_or_else(|| failure("resolution requires a durable send-start marker"))?;

        let claim = regular(attempt)?;
        let marker = regular(&attempt.with_extension("started.json"))?;

        let outcome = match inspection.state {
            AttemptState::UncertainRecorded => {
                Some(regular(&attempt.with_extension("outcome.json"))?)
            }
            _ => None,
        };

        let earliest = match &outcome {
            Some(value) => value["recorded_at_ms"]
                .as_u64()
                .ok_or_else(|| failure("missing original outcome timestamp"))?,
            None => started_at,
        };

        let approved: ApprovedPlan =
            serde_json::from_value(claim["approved_plan"].clone()).map_err(convert)?;

        approved.validate(inspection.claimed_at_ms)?;
        approved.validate(started_at)?;

        Ok(Self {
            approved,
            state: inspection.state,
            earliest,
            claim_hash: hash_value(&claim)?,
            marker_hash: hash_value(&marker)?,
            outcome_hash: outcome.as_ref().map(hash_value).transpose()?,
        })
    }
}

fn publish(
    attempt: &Path,
    original: &Original,
    evidence: &ResolutionEvidence,
) -> Result<ResolvedIdentity, SubmitError> {
    let (record, identity) = reconstruct(original, evidence)?;

    let plan = original.approved.plan();

    let current = Original::load(attempt, plan.portfolio_id(), plan.mode())?;

    let (expected, _) = reconstruct(&current, evidence)?;

    if record != expected {
        return Err(failure("original attempt changed during resolution"));
    }

    write_new(&resolution_path(attempt), &record)?;

    Ok(identity)
}

fn reconstruct(
    original: &Original,
    evidence: &ResolutionEvidence,
) -> Result<(Value, ResolvedIdentity), SubmitError> {
    let plan = original.approved.plan();

    if evidence.portfolio_id != plan.portfolio_id()
        || evidence.started_at_ms <= original.earliest
        || evidence.finished_at_ms < evidence.started_at_ms
    {
        return Err(failure(
            "resolution portfolio or observation timestamps mismatch",
        ));
    }

    let order_id = search(&evidence.pages, plan.product_id(), plan.client_order_id())?;

    verify_lookup(
        &evidence.lookup,
        plan.payload(),
        &order_id,
        plan.portfolio_id(),
    )?;

    let identity = ResolvedIdentity {
        plan_digest: plan.digest().to_owned(),
        portfolio_id: plan.portfolio_id().to_owned(),
        client_order_id: plan.client_order_id().to_owned(),
        product_id: plan.product_id().to_owned(),
        venue_order_id: order_id,
        observed_at_ms: evidence.finished_at_ms,
    };

    let body = json!({
        "mode": plan.mode(),
        "original_state": original.state,
        "claim_sha256": original.claim_hash,
        "marker_sha256": original.marker_hash,
        "outcome_sha256": original.outcome_hash,
        "identity": identity,
        "evidence": evidence
    });

    let record = json!({
        "version": 1,
        "sha256": hash_value(&body)?,
        "body": body
    });

    Ok((record, identity))
}

/// Capture and persist positive live identity evidence using GET requests only.
/// The lease must be the same portfolio lock used by submission.
#[cfg(feature = "live-trading")]
pub fn record_live_resolution(
    attempt: impl AsRef<Path>,
    lease: &PortfolioLease,
    env_file: impl AsRef<Path>,
) -> Result<ResolvedIdentity, SubmitError> {
    use crate::now_millis;
    use crate::trading::TradingSession;

    let attempt = attempt.as_ref();

    let original = Original::load(attempt, lease.portfolio_id(), PlanMode::SupervisedLive)?;

    if resolution_exists(attempt)? {
        return Err(failure("resolution already exists; recover it instead"));
    }

    let plan = original.approved.plan();
    let started_at_ms = now_millis()?;

    if started_at_ms <= original.earliest {
        return Err(failure("resolution clock does not follow original attempt"));
    }

    let session = TradingSession::readonly_from_env_file(env_file.as_ref())?;

    if session.permissions()?.portfolio_uuid != plan.portfolio_id() {
        return Err(failure("read-only key portfolio differs from claim"));
    }

    let pages = collect_pages(|cursor| {
        let mut query = vec![
            ("limit", "100".to_owned()),
            ("product_ids", plan.product_id().to_owned()),
            ("product_type", "SPOT".to_owned()),
        ];

        if let Some(cursor) = cursor {
            query.push(("cursor", cursor.to_owned()));
        }

        session.get("/api/v3/brokerage/orders/historical/batch", &query)
    })?;

    let order_id = search(&pages, plan.product_id(), plan.client_order_id())?;

    let lookup = session.lookup_order(&order_id)?;

    if session.permissions()?.portfolio_uuid != plan.portfolio_id() {
        return Err(failure("read-only key portfolio changed"));
    }

    let evidence = ResolutionEvidence {
        portfolio_id: plan.portfolio_id().to_owned(),
        started_at_ms,
        finished_at_ms: now_millis()?,
        pages,
        lookup,
    };

    publish(attempt, &original, &evidence)
}

#[cfg(any(test, feature = "live-trading"))]
fn collect_pages(
    mut fetch: impl FnMut(Option<&str>) -> Result<Value, SubmitError>,
) -> Result<Vec<OrderPage>, SubmitError> {
    let mut pages = Vec::new();
    let mut cursor: Option<String> = None;
    let mut seen = BTreeSet::new();
    let mut bytes = 0usize;
    let mut count = 0usize;

    for _ in 0..MAX_PAGES {
        let response = fetch(cursor.as_deref())?;

        check_proof(&response)?;

        let orders = response["orders"]
            .as_array()
            .ok_or_else(|| failure("missing order page records"))?;

        count = count
            .checked_add(orders.len())
            .ok_or_else(|| failure("order count overflow"))?;

        bytes = bytes
            .checked_add(serde_json::to_vec(&response).map_err(convert)?.len())
            .ok_or_else(|| failure("order evidence size overflow"))?;

        if count > MAX_ORDERS || bytes > crate::MAX_FILE_BYTES {
            return Err(failure("order evidence exceeds collection limit"));
        }

        let next = if response["has_next"]
            .as_bool()
            .ok_or_else(|| failure("missing order pagination flag"))?
        {
            let next = field(&response, "cursor")?;

            if next.len() > 4096 || !seen.insert(next.to_owned()) {
                return Err(failure("invalid or repeated order cursor"));
            }

            Some(next.to_owned())
        } else {
            None
        };

        pages.push(OrderPage {
            requested_cursor: cursor,
            response,
        });

        cursor = next;

        if cursor.is_none() {
            return Ok(pages);
        }
    }

    Err(failure("order pagination limit exceeded"))
}

fn search(
    pages: &[OrderPage],
    product_id: &str,
    client_order_id: &str,
) -> Result<String, SubmitError> {
    if pages.is_empty() || pages.len() > MAX_PAGES {
        return Err(failure("invalid order page count"));
    }

    let mut records = Vec::new();
    let mut expected = None;
    let mut cursors = BTreeSet::new();

    for (index, page) in pages.iter().enumerate() {
        if page.requested_cursor.as_deref() != expected {
            return Err(failure("order page cursor chain mismatch"));
        }

        check_proof(&page.response)?;

        let has_next = page.response["has_next"]
            .as_bool()
            .ok_or_else(|| failure("missing order pagination flag"))?;

        if has_next == (index + 1 == pages.len()) {
            return Err(failure("incomplete or inconsistent order pagination"));
        }

        let orders = page.response["orders"]
            .as_array()
            .ok_or_else(|| failure("missing order page records"))?;

        if orders.len() > MAX_ORDERS - records.len() {
            return Err(failure("order history exceeds record limit"));
        }

        for raw in orders {
            let order: HistoricalOrder = serde_json::from_value(raw.clone()).map_err(convert)?;

            order_lookup_path(&order.order_id).map_err(convert)?;

            if order.client_order_id.is_empty() || order.status.is_empty() {
                return Err(failure("incomplete order history identity"));
            }

            records.push(order);
        }

        expected = if has_next {
            let cursor = field(&page.response, "cursor")?;

            if cursor.len() > 4096 || !cursors.insert(cursor) {
                return Err(failure("invalid or repeated order cursor"));
            }

            Some(cursor)
        } else {
            None
        };
    }

    let history = History::from_records(product_id, records, Vec::new()).map_err(convert)?;

    let mut matches = history
        .orders()
        .filter(|order| order.client_order_id == client_order_id);

    let order = matches
        .next()
        .ok_or_else(|| failure("no matching client ID; submission remains unresolved"))?;

    if matches.next().is_some() || order.side != "BUY" {
        return Err(failure("ambiguous or mismatched client order identity"));
    }

    Ok(order.order_id.clone())
}

fn verify_lookup(
    response: &Value,
    payload: &Value,
    order_id: &str,
    portfolio_id: &str,
) -> Result<(), SubmitError> {
    check_proof(response)?;

    let order = &response["order"];

    if order["order_id"].as_str() != Some(order_id)
        || order["client_order_id"] != payload["client_order_id"]
        || order["product_id"] != payload["product_id"]
        || order["retail_portfolio_id"].as_str() != Some(portfolio_id)
        || order["product_type"].as_str() != Some("SPOT")
        || order["side"].as_str() != Some("BUY")
        || order["size_in_quote"].as_bool() != Some(false)
    {
        return Err(failure("targeted order identity or portfolio mismatch"));
    }

    let saved = &payload["order_configuration"]["limit_limit_gtc"];

    let configuration = &order["order_configuration"];
    let observed = &configuration["limit_limit_gtc"];

    if configuration.as_object().map(|map| map.len()) != Some(1)
        || observed["post_only"].as_bool() != Some(true)
        || decimal(observed, "base_size")? != decimal(saved, "base_size")?
        || decimal(observed, "limit_price")? != decimal(saved, "limit_price")?
    {
        return Err(failure(
            "targeted order differs from the approved configuration",
        ));
    }

    field(order, "status")?;

    if decimal(order, "filled_size")?
        .compare(decimal(saved, "base_size")?)
        .map_err(convert)?
        .is_gt()
    {
        return Err(failure("observed fill exceeds approved quantity"));
    }

    Ok(())
}

fn check_proof(value: &Value) -> Result<(), SubmitError> {
    if value
        .get("proof_token_required")
        .is_some_and(|flag| flag.as_bool() != Some(false))
    {
        return Err(failure("additional venue authentication required"));
    }

    Ok(())
}

fn field<'a>(value: &'a Value, name: &str) -> Result<&'a str, SubmitError> {
    value[name]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| failure(format!("missing {name}")))
}

fn decimal(value: &Value, name: &str) -> Result<ExactDecimal, SubmitError> {
    ExactDecimal::parse(field(value, name)?).map_err(convert)
}

fn regular(path: &Path) -> Result<Value, SubmitError> {
    if !fs::symlink_metadata(path)
        .map_err(convert)?
        .file_type()
        .is_file()
    {
        return Err(failure("resolution requires regular evidence files"));
    }

    read_json(path)
}

fn convert(error: impl std::fmt::Display) -> SubmitError {
    failure(error.to_string())
}

#[cfg(test)]
mod tests;
