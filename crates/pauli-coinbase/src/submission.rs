//! Pure classification of order-submission responses.
//!
//! This module sends no requests and changes no order state.
//!
//! An acknowledgment is not a fill. A declined request does not prove
//! that an earlier request with the same client ID was never accepted.
//!
//! No classification grants permission to automatically resend.

use pauli_core::{ClientOrderId, Side};
use serde::Deserialize;

use crate::reconciliation::order_lookup_path;
use crate::{CoinbaseError, validate_product_id};

const MAX_RESPONSE_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone)]
pub struct SubmissionExpectation {
    client_order_id: ClientOrderId,
    product_id: String,
    side: Side,
}

impl SubmissionExpectation {
    pub fn new(
        client_order_id: ClientOrderId,
        product_id: impl Into<String>,
        side: Side,
    ) -> Result<Self, CoinbaseError> {
        let product_id = product_id.into();
        validate_product_id(&product_id)?;

        Ok(Self {
            client_order_id,
            product_id,
            side,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptedOrder {
    pub venue_order_id: String,
    pub client_order_id: ClientOrderId,
    pub product_id: String,
    pub side: Side,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclinedRequest {
    pub code: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UncertainReason {
    TransportFailure,
    HttpFailure,
    OversizedResponse,
    InvalidResponse,
    IdentityMismatch,
    PossibleDuplicate,
    UnrecognizedFailure,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubmissionOutcome {
    Accepted(AcceptedOrder),
    Declined(DeclinedRequest),
    Uncertain(UncertainReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryAction {
    TrackDestinationOrder,
    ReviewDecline,
    ReconcileByClientId,
}

impl SubmissionOutcome {
    pub fn recovery_action(&self) -> RecoveryAction {
        match self {
            Self::Accepted(_) => RecoveryAction::TrackDestinationOrder,
            Self::Declined(_) => RecoveryAction::ReviewDecline,
            Self::Uncertain(_) => RecoveryAction::ReconcileByClientId,
        }
    }
}

#[derive(Deserialize)]
struct WireResponse {
    success: bool,
    success_response: Option<WireAccepted>,
    error_response: Option<WireDeclined>,
}

#[derive(Deserialize)]
struct WireAccepted {
    order_id: String,
    client_order_id: String,
    product_id: String,
    side: String,
}

#[derive(Deserialize)]
struct WireDeclined {
    error: Option<String>,
    new_order_failure_reason: Option<String>,
    preview_failure_reason: Option<String>,
}

/// Classifies a completed HTTP response associated with one request.
///
/// A non-success HTTP status remains uncertain. Its body is not used
/// to conclude that no destination order exists.
pub fn classify_response(
    expected: &SubmissionExpectation,
    http_status: u16,
    body: &[u8],
) -> SubmissionOutcome {
    use SubmissionOutcome::Uncertain;

    if !(200..300).contains(&http_status) {
        return Uncertain(UncertainReason::HttpFailure);
    }

    if body.len() > MAX_RESPONSE_BYTES {
        return Uncertain(UncertainReason::OversizedResponse);
    }

    let response: WireResponse = match serde_json::from_slice(body) {
        Ok(response) => response,
        Err(_) => return Uncertain(UncertainReason::InvalidResponse),
    };

    if response.success {
        if response.error_response.is_some() {
            return Uncertain(UncertainReason::InvalidResponse);
        }

        let Some(accepted) = response.success_response else {
            return Uncertain(UncertainReason::InvalidResponse);
        };

        if order_lookup_path(&accepted.order_id).is_err() {
            return Uncertain(UncertainReason::InvalidResponse);
        }

        let expected_side = match expected.side {
            Side::Buy => "BUY",
            Side::Sell => "SELL",
        };

        if accepted.client_order_id != expected.client_order_id.as_str()
            || accepted.product_id != expected.product_id
            || accepted.side != expected_side
        {
            return Uncertain(UncertainReason::IdentityMismatch);
        }

        return SubmissionOutcome::Accepted(AcceptedOrder {
            venue_order_id: accepted.order_id,
            client_order_id: expected.client_order_id.clone(),
            product_id: expected.product_id.clone(),
            side: expected.side,
        });
    }

    if response.success_response.is_some() {
        return Uncertain(UncertainReason::InvalidResponse);
    }

    let Some(declined) = response.error_response else {
        return Uncertain(UncertainReason::InvalidResponse);
    };

    let reasons = [
        declined.new_order_failure_reason,
        declined.preview_failure_reason,
        declined.error,
    ];

    if reasons
        .iter()
        .flatten()
        .any(|value| value.to_ascii_uppercase().contains("DUPLICATE"))
    {
        return Uncertain(UncertainReason::PossibleDuplicate);
    }

    let code = reasons
        .into_iter()
        .flatten()
        .find(|value| !value.trim().is_empty());

    let Some(code) = code else {
        return Uncertain(UncertainReason::InvalidResponse);
    };

    if code.len() > 256 || code.to_ascii_uppercase().contains("UNKNOWN") {
        return Uncertain(UncertainReason::UnrecognizedFailure);
    }

    SubmissionOutcome::Declined(DeclinedRequest { code })
}
