//! Restricted Coinbase order operations.
//!
//! These operations are transport-level requests. They do not
//! independently authorize submission, establish durable claims,
//! or interpret venue execution outcomes.
//!
//! The calling orchestration layer remains responsible for
//! approval, admission, claim persistence and reconciliation.

use pauli_coinbase::reconciliation::order_lookup_path;
use serde_json::{Value, json};

use super::endpoints::{CANCEL, ORDERS};
use super::session::TradingSession;

use crate::transport::{HttpReply, TransportFailure};
use crate::{SubmitError, failure};

impl TradingSession {
    /// Retrieve an individual order using its venue order ID.
    ///
    /// The identifier is validated before constructing an
    /// authenticated request.
    ///
    /// Lookup is permitted for both credential classes.
    pub(crate) fn lookup_order(
        &self,
        order_id: &str,
    ) -> Result<Value, SubmitError> {
        let path = order_lookup_path(order_id)
            .map_err(|error| failure(error.to_string()))?;

        self.get(&path, &[])
    }

    /// Transmit one previously authorized order payload.
    ///
    /// The calling orchestration layer must already have persisted
    /// the appropriate submission claim.
    ///
    /// This operation is never automatically retried.
    ///
    /// The returned HTTP reply must be classified separately.
    /// An accepted submission does not establish a confirmed fill.
    pub(crate) fn submit_order(
        &self,
        payload: &Value,
    ) -> Result<HttpReply, TransportFailure> {
        self.post(ORDERS, payload)
    }

    /// Transmit a cancellation request for one venue order ID.
    ///
    /// The calling orchestration layer must bind the cancellation
    /// to the original accepted order and persist its intent
    /// before calling this function.
    ///
    /// A cancellation acknowledgment does not establish that
    /// the order has reached a cancelled terminal state.
    pub(crate) fn cancel_order(
        &self,
        order_id: &str,
    ) -> Result<HttpReply, TransportFailure> {
        order_lookup_path(order_id)
            .map_err(|_| TransportFailure::Connection)?;

        self.post(
            CANCEL,
            &json!({
                "order_ids": [order_id]
            }),
        )
    }
}
