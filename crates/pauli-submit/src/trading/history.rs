//! Conservative inspection of Coinbase order history.
//!
//! The inspection does not depend on venue-side order status
//! filters. Every returned order is classified locally.
//!
//! Incomplete, inconsistent or inaccessible history must never
//! be interpreted as evidence that no working orders exist.
//!
//! History inspection is observational and is not an atomic
//! snapshot of the destination portfolio.

use std::collections::HashSet;

use pauli_coinbase::reconciliation::order_lookup_path;
use serde::Deserialize;

use super::endpoints::HISTORY;
use super::session::TradingSession;

use crate::{SubmitError, failure};

pub(super) const HISTORY_PAGE_SIZE: usize = 100;
pub(super) const MAX_HISTORY_PAGES: usize = 100;

const MAX_CURSOR_LENGTH: usize = 4096;

/// Minimal order information required for admission inspection.
///
/// Additional venue fields are deliberately ignored.
#[derive(Deserialize)]
pub(super) struct HistoryOrder {
    pub(super) order_id: String,
    pub(super) status: String,
}

/// One authenticated page of destination order history.
#[derive(Deserialize)]
pub(super) struct HistoryPage {
    pub(super) orders: Vec<HistoryOrder>,
    pub(super) has_next: bool,
    pub(super) cursor: Option<String>,

    #[serde(default)]
    pub(super) proof_token_required: bool,
}

impl TradingSession {
    /// Inspect order history visible to the authenticated portfolio.
    ///
    /// No product, date or order-status filters are applied.
    /// The venue's existing default placement-source scope is
    /// retained.
    ///
    /// This operation does not submit or cancel orders.
    pub(crate) fn ensure_no_open_orders(
        &self,
    ) -> Result<(), SubmitError> {
        verify_clear_history(|query| {
            self.get(HISTORY, query)
        })
    }
}

/// Accept only explicitly recognized terminal order statuses.
///
/// Anything else, including an unknown future venue status,
/// blocks supervised execution.
pub(super) fn terminal_order_status(status: &str) -> bool {
    matches!(
        status,
        "FILLED" | "CANCELLED" | "EXPIRED" | "FAILED"
    )
}

/// Inspect every returned history page before permitting
/// supervised execution.
///
/// The fetch operation is injected so that pagination and
/// admission behavior can be verified without network access.
pub(super) fn verify_clear_history(
    mut fetch: impl FnMut(
        &[(&str, String)],
    ) -> Result<HistoryPage, SubmitError>,
) -> Result<(), SubmitError> {
    let mut cursor: Option<String> = None;

    let mut seen_cursors = HashSet::new();
    let mut seen_orders = HashSet::new();

    for page_number in 1..=MAX_HISTORY_PAGES {
        let mut query = vec![
            ("limit", HISTORY_PAGE_SIZE.to_string()),
        ];

        if let Some(value) = cursor.as_ref() {
            query.push(("cursor", value.clone()));
        }

        let page = fetch(&query).map_err(|error| {
            failure(format!(
                "open-order scan page {page_number}: {error}"
            ))
        })?;

        if page.proof_token_required {
            return Err(failure(
                "open-order history requires additional venue authentication",
            ));
        }

        if page.orders.len() > HISTORY_PAGE_SIZE {
            return Err(failure(
                "open-order history exceeded requested page size",
            ));
        }

        if page.has_next && page.orders.is_empty() {
            return Err(failure(
                "empty open-order history page advertises more results",
            ));
        }

        for order in page.orders {
            if order_lookup_path(&order.order_id).is_err() {
                return Err(failure(
                    "open-order history contains invalid order identity",
                ));
            }

            if !seen_orders.insert(order.order_id) {
                return Err(failure(
                    "duplicate order identity during history pagination",
                ));
            }

            if !terminal_order_status(&order.status) {
                return Err(failure(
                    "supervised pilot requires no existing nonterminal \
                     or unknown destination orders",
                ));
            }
        }

        if !page.has_next {
            return Ok(());
        }

        let next = page.cursor.ok_or_else(|| {
            failure(
                "open-order history omitted continuation cursor",
            )
        })?;

        if next.is_empty()
            || next.len() > MAX_CURSOR_LENGTH
        {
            return Err(failure(
                "invalid open-order history continuation cursor",
            ));
        }

        if !seen_cursors.insert(next.clone()) {
            return Err(failure(
                "repeated open-order history continuation cursor",
            ));
        }

        cursor = Some(next);
    }

    Err(failure(
        "open-order history page limit exceeded; \
         complete inspection required",
    ))
}
