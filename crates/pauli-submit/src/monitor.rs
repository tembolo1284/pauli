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
