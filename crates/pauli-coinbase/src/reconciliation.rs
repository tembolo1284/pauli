//! Read-only destination-order observation and client-ID search.
//!
//! These operations do not update local lifecycle state, reconcile
//! executions, authorize resubmission or write journal records.
//!
//! A client-ID search examines history returned by the existing
//! history integration. A missing match is not proof of rejection.

use pauli_core::{ClientOrderId, Side};
use serde::Deserialize;

use crate::authenticated::ReadOnlyClient;
use crate::history::{HistoricalOrder, History};
use crate::{CoinbaseError, validate_product_id};

const ORDER_PREFIX: &str = "/api/v3/brokerage/orders/historical/";

/// Selected identity fields expected from one destination order.
///
/// Account identity, original quantity, price and configuration still
/// require validation before automated reconciliation is possible.
#[derive(Debug, Clone)]
pub struct OrderExpectation {
    venue_order_id: String,
    client_order_id: ClientOrderId,
    product_id: String,
    side: Side,
}

impl OrderExpectation {
    pub fn new(
        venue_order_id: impl Into<String>,
        client_order_id: ClientOrderId,
        product_id: impl Into<String>,
        side: Side,
    ) -> Result<Self, CoinbaseError> {
        let venue_order_id = venue_order_id.into();
        let product_id = product_id.into();

        order_lookup_path(&venue_order_id)?;
        validate_product_id(&product_id)?;

        Ok(Self {
            venue_order_id,
            client_order_id,
            product_id,
            side,
        })
    }

    pub fn venue_order_id(&self) -> &str {
        &self.venue_order_id
    }

    pub fn client_order_id(&self) -> &ClientOrderId {
        &self.client_order_id
    }

    pub fn product_id(&self) -> &str {
        &self.product_id
    }

    pub fn side(&self) -> Side {
        self.side
    }
}

/// Expected identity when the destination order ID is unknown.
#[derive(Debug, Clone)]
pub struct ClientOrderExpectation {
    client_order_id: ClientOrderId,
    product_id: String,
    side: Side,
}

impl ClientOrderExpectation {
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

    pub fn client_order_id(&self) -> &ClientOrderId {
        &self.client_order_id
    }

    pub fn product_id(&self) -> &str {
        &self.product_id
    }

    pub fn side(&self) -> Side {
        self.side
    }
}

/// A destination observation, not a local lifecycle transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObservedState {
    /// Destination reported OPEN. Execution accounting is still needed.
    Working,

    /// A recognized terminal status was reported. Execution and fee
    /// recovery may still be required.
    Terminal,

    /// Pending or unfamiliar status requires further evidence.
    Unresolved,
}

#[derive(Debug)]
pub struct OrderAssessment {
    pub observed_state: ObservedState,
    pub order: HistoricalOrder,
}

#[derive(Debug)]
pub enum ClientOrderSearch {
    /// No match in the returned history. Do not automatically resend.
    NoMatch,

    /// Exactly one destination order matched the selected identity.
    Found(OrderAssessment),
}

#[derive(Deserialize)]
struct OrderResponse {
    order: HistoricalOrder,
    #[serde(default)]
    proof_token_required: bool,
}

impl ReadOnlyClient {
    /// Reads one already-known destination order.
    pub fn observe_order(
        &self,
        expected: &OrderExpectation,
    ) -> Result<OrderAssessment, CoinbaseError> {
        self.key_permissions()?.validate_read_only()?;

        let path = order_lookup_path(expected.venue_order_id())?;
        let response: OrderResponse = self.get(&path, &[])?;

        if response.proof_token_required {
            return Err(failure(
                "Coinbase requires additional authentication for lookup",
            ));
        }

        assess_order(expected, response.order)
    }

    /// Searches product history for a client order ID.
    ///
    /// This uses the existing bounded order-and-fill history scan.
    /// It is not a dedicated server-side client-ID lookup.
    ///
    /// Pagination or consistency errors propagate without returning a
    /// partial search result.
    pub fn find_order_by_client_id(
        &self,
        expected: &ClientOrderExpectation,
    ) -> Result<ClientOrderSearch, CoinbaseError> {
        let history = self.history(expected.product_id())?;
        find_client_order(&history, expected)
    }
}

/// Searches an already-collected history observation.
///
/// Identical repeated observations were deduplicated by History.
/// Two different destination order IDs sharing the requested client ID
/// are ambiguous and fail this search.
pub fn find_client_order(
    history: &History,
    expected: &ClientOrderExpectation,
) -> Result<ClientOrderSearch, CoinbaseError> {
    if history.product_id() != expected.product_id() {
        return Err(failure("history product does not match search"));
    }

    let mut matches = history
        .orders()
        .filter(|order| order.client_order_id == expected.client_order_id().as_str());

    let Some(order) = matches.next() else {
        return Ok(ClientOrderSearch::NoMatch);
    };

    if matches.next().is_some() {
        return Err(failure(
            "multiple destination orders share the requested client ID",
        ));
    }

    let identity = OrderExpectation::new(
        order.order_id.clone(),
        expected.client_order_id().clone(),
        expected.product_id().to_owned(),
        expected.side(),
    )?;

    let assessment = assess_order(&identity, order.clone())?;

    Ok(ClientOrderSearch::Found(assessment))
}

/// Checks selected identity fields and classifies a destination report.
///
/// Cumulative filled_size is retained as text. It must not be emitted
/// as a new incremental execution.
pub fn assess_order(
    expected: &OrderExpectation,
    order: HistoricalOrder,
) -> Result<OrderAssessment, CoinbaseError> {
    if order.order_id != expected.venue_order_id {
        return Err(failure("destination order identifier mismatch"));
    }

    if order.client_order_id != expected.client_order_id.as_str() {
        return Err(failure("client order identifier mismatch"));
    }

    if order.product_id != expected.product_id {
        return Err(failure("destination product mismatch"));
    }

    let expected_side = match expected.side {
        Side::Buy => "BUY",
        Side::Sell => "SELL",
    };

    if order.side != expected_side {
        return Err(failure("destination order side mismatch"));
    }

    let observed_state = match order.status.as_str() {
        "OPEN" => ObservedState::Working,
        "FILLED" | "CANCELLED" | "EXPIRED" | "FAILED" => ObservedState::Terminal,
        _ => ObservedState::Unresolved,
    };

    Ok(OrderAssessment {
        observed_state,
        order,
    })
}

/// Builds a path from an opaque, restricted destination identifier.
pub fn order_lookup_path(venue_order_id: &str) -> Result<String, CoinbaseError> {
    if !valid_order_id(venue_order_id) {
        return Err(failure("invalid destination order identifier"));
    }

    Ok(format!("{ORDER_PREFIX}{venue_order_id}"))
}

pub(crate) fn is_order_lookup_path(path: &str) -> bool {
    path.strip_prefix(ORDER_PREFIX).is_some_and(valid_order_id)
}

fn valid_order_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value != "batch"
        && value != "fills"
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn failure(message: impl Into<String>) -> CoinbaseError {
    CoinbaseError::new(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_allowlist_requires_one_valid_identifier() {
        assert!(is_order_lookup_path(
            "/api/v3/brokerage/orders/historical/venue-order-1"
        ));

        for path in [
            "/api/v3/brokerage/orders/historical/",
            "/api/v3/brokerage/orders/historical/batch",
            "/api/v3/brokerage/orders/historical/fills",
            "/api/v3/brokerage/orders/historical/a/b",
            "/api/v3/brokerage/orders/historical/../accounts",
            "/api/v3/brokerage/orders/historical/a?x=1",
            "/api/v3/brokerage/orders",
            "https://example.com/order",
        ] {
            assert!(!is_order_lookup_path(path), "unexpectedly allowed {path:?}");
        }
    }
}
