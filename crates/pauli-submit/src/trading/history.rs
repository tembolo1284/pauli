//! Inspect visible order history before a new submission.
//! Recovery intentionally searches for an existing ID on a separate path.
use std::collections::HashSet;

use pauli_coinbase::reconciliation::order_lookup_path;
use pauli_core::ClientOrderId;
use serde::Deserialize;

use super::endpoints::HISTORY;
use super::session::TradingSession;
use crate::{SubmitError, failure};

#[cfg(test)]
mod restart;
#[cfg(test)]
mod tests;

pub(super) const HISTORY_PAGE_SIZE: usize = 100;
pub(super) const MAX_HISTORY_PAGES: usize = 100;
const MAX_CURSOR_LENGTH: usize = 4096;

#[derive(Deserialize)]
pub(super) struct HistoryOrder {
    pub(super) order_id: String,
    pub(super) status: String,
}

#[derive(Deserialize)]
struct ListedOrder {
    client_order_id: String,
    #[serde(flatten)]
    order: HistoryOrder,
}

#[derive(Deserialize)]
pub(super) struct HistoryPage<T = HistoryOrder> {
    pub(super) orders: Vec<T>,
    pub(super) has_next: bool,
    pub(super) cursor: Option<String>,
    #[serde(default)]
    pub(super) proof_token_required: bool,
}

impl TradingSession {
    pub(crate) fn check_new_order_history(&self, candidate: &str) -> Result<(), SubmitError> {
        verify_candidate_history(candidate, |query| self.get(HISTORY, query))
    }
}

fn verify_candidate_history(
    candidate: &str,
    fetch: impl FnMut(&[(&str, String)]) -> Result<HistoryPage<ListedOrder>, SubmitError>,
) -> Result<(), SubmitError> {
    ClientOrderId::new(candidate.to_owned()).map_err(|_| failure("invalid proposed client ID"))?;
    scan(fetch, |row| {
        let id = row.client_order_id;
        if id.is_empty() || id.trim() != id || id.chars().any(char::is_control) {
            return Err(failure(
                "incomplete or malformed client ID in order history",
            ));
        }
        if id == candidate {
            return Err(failure(
                "proposed client ID already appears in venue history. Preserve evidence and stop",
            ));
        }
        Ok(row.order)
    })
}

pub(super) fn terminal_order_status(status: &str) -> bool {
    matches!(status, "FILLED" | "CANCELLED" | "EXPIRED" | "FAILED")
}

// Existing pagination fixtures model only order ID and status.
#[cfg(test)]
pub(super) fn verify_clear_history(
    fetch: impl FnMut(&[(&str, String)]) -> Result<HistoryPage, SubmitError>,
) -> Result<(), SubmitError> {
    scan(fetch, Ok)
}

fn scan<T>(
    mut fetch: impl FnMut(&[(&str, String)]) -> Result<HistoryPage<T>, SubmitError>,
    check: impl Fn(T) -> Result<HistoryOrder, SubmitError>,
) -> Result<(), SubmitError> {
    let mut cursor: Option<String> = None;
    let mut seen_cursors = HashSet::new();
    let mut seen_orders = HashSet::new();

    for number in 1..=MAX_HISTORY_PAGES {
        let mut query = vec![("limit", HISTORY_PAGE_SIZE.to_string())];
        if let Some(value) = &cursor {
            query.push(("cursor", value.clone()));
        }

        let page = fetch(&query)
            .map_err(|error| failure(format!("order history page {number}: {error}")))?;
        if page.proof_token_required {
            return Err(failure(
                "order history requires additional venue authentication",
            ));
        }
        if page.orders.len() > HISTORY_PAGE_SIZE || (page.has_next && page.orders.is_empty()) {
            return Err(failure("oversized or incomplete order history page"));
        }

        for row in page.orders {
            let order = check(row)?;
            if order_lookup_path(&order.order_id).is_err() || !seen_orders.insert(order.order_id) {
                return Err(failure("invalid or duplicate venue order identity"));
            }
            if !terminal_order_status(&order.status) {
                return Err(failure("nonterminal or unknown order blocks admission"));
            }
        }

        if !page.has_next {
            return Ok(());
        }
        let next = page
            .cursor
            .ok_or_else(|| failure("missing order history cursor"))?;
        if next.trim().is_empty()
            || next.len() > MAX_CURSOR_LENGTH
            || !seen_cursors.insert(next.clone())
        {
            return Err(failure("invalid or repeated order history cursor"));
        }
        cursor = Some(next);
    }
    Err(failure("order history page limit exceeded"))
}
