//! Read-only order and execution history.
//!
//! These paginated reads are not an atomic account snapshot.
//! No lifecycle changes or journal writes occur here.
//!
//! Decimal amounts remain strings. Fill size may be quote-denominated,
//! so these reports must not be treated as normalized core fills.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use crate::authenticated::ReadOnlyClient;
use crate::{CoinbaseError, validate_product_id};

const ORDERS_PATH: &str = "/api/v3/brokerage/orders/historical/batch";
const FILLS_PATH: &str = "/api/v3/brokerage/orders/historical/fills";

const PAGE_SIZE: usize = 100;
const MAX_PAGES: usize = 100;
const MAX_RECORDS: usize = 10_000;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct HistoricalOrder {
    pub order_id: String,
    pub client_order_id: String,
    pub product_id: String,
    pub side: String,
    pub status: String,
    pub filled_size: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct HistoricalFill {
    pub entry_id: String,
    pub trade_id: String,
    pub order_id: String,
    pub product_id: String,
    pub side: String,
    pub price: String,
    pub size: String,
    pub size_in_quote: bool,
    pub commission: String,
    pub trade_time: String,
}

#[derive(Deserialize)]
struct OrdersPage {
    orders: Vec<HistoricalOrder>,
    has_next: bool,
    cursor: Option<String>,
    #[serde(default)]
    proof_token_required: bool,
}

#[derive(Deserialize)]
struct FillsPage {
    fills: Vec<HistoricalFill>,
    cursor: Option<String>,
    #[serde(default)]
    proof_token_required: bool,
}

/// Validated, deduplicated selected fields from two history scans.
///
/// This is an observation of destination history, not a reconciled
/// local execution state.
#[derive(Debug)]
pub struct History {
    product_id: String,
    orders: BTreeMap<String, HistoricalOrder>,
    fills: BTreeMap<String, HistoricalFill>,
    duplicate_orders: usize,
    duplicate_fills: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub struct HistorySummary {
    pub unique_orders: usize,
    pub unique_fills: usize,
    pub duplicate_orders: usize,
    pub duplicate_fills: usize,
    pub fills_without_returned_order: usize,
    pub quote_sized_fills: usize,
    pub orders_by_status: BTreeMap<String, usize>,
}

impl History {
    /// Validates and deduplicates supplied observations.
    ///
    /// Identical selected fields are accepted as repeated delivery.
    /// Conflicting selected fields fail the report.
    ///
    /// Unknown JSON fields are not retained or compared.
    pub fn from_records(
        product_id: &str,
        orders: Vec<HistoricalOrder>,
        fills: Vec<HistoricalFill>,
    ) -> Result<Self, CoinbaseError> {
        validate_product_id(product_id)?;

        if orders.len() > MAX_RECORDS || fills.len() > MAX_RECORDS {
            return Err(failure("history record limit exceeded"));
        }

        let mut history = Self {
            product_id: product_id.to_owned(),
            orders: BTreeMap::new(),
            fills: BTreeMap::new(),
            duplicate_orders: 0,
            duplicate_fills: 0,
        };

        for order in orders {
            if order.order_id.is_empty() || order.product_id != product_id {
                return Err(failure("order has missing identity or unexpected product"));
            }

            if let Some(existing) = history.orders.get(&order.order_id) {
                if existing != &order {
                    return Err(failure("conflicting observations for an order identifier"));
                }

                history.duplicate_orders += 1;
            } else {
                history.orders.insert(order.order_id.clone(), order);
            }
        }

        for fill in fills {
            if fill.entry_id.is_empty()
                || fill.order_id.is_empty()
                || fill.trade_id.is_empty()
                || fill.product_id != product_id
            {
                return Err(failure("fill has missing identity or unexpected product"));
            }

            if let Some(existing) = history.fills.get(&fill.entry_id) {
                if existing != &fill {
                    return Err(failure(
                        "conflicting observations for a fill entry identifier",
                    ));
                }

                history.duplicate_fills += 1;
            } else {
                history.fills.insert(fill.entry_id.clone(), fill);
            }
        }

        Ok(history)
    }

    pub fn product_id(&self) -> &str {
        &self.product_id
    }

    pub fn orders(&self) -> impl Iterator<Item = &HistoricalOrder> {
        self.orders.values()
    }

    pub fn fills(&self) -> impl Iterator<Item = &HistoricalFill> {
        self.fills.values()
    }

    pub fn summary(&self) -> HistorySummary {
        let mut orders_by_status = BTreeMap::new();

        for order in self.orders.values() {
            *orders_by_status.entry(order.status.clone()).or_insert(0) += 1;
        }

        HistorySummary {
            unique_orders: self.orders.len(),
            unique_fills: self.fills.len(),
            duplicate_orders: self.duplicate_orders,
            duplicate_fills: self.duplicate_fills,
            fills_without_returned_order: self
                .fills
                .values()
                .filter(|fill| !self.orders.contains_key(&fill.order_id))
                .count(),
            quote_sized_fills: self
                .fills
                .values()
                .filter(|fill| fill.size_in_quote)
                .count(),
            orders_by_status,
        }
    }
}

impl ReadOnlyClient {
    /// Reads history visible to the key for one spot product.
    ///
    /// Results can change during pagination. Completion means the
    /// endpoints reached their pagination boundary, not that all
    /// historical activity exists in these APIs.
    pub fn history(&self, product_id: &str) -> Result<History, CoinbaseError> {
        validate_product_id(product_id)?;
        self.key_permissions()?.validate_read_only()?;

        let orders = self.fetch_orders(product_id)?;
        let fills = self.fetch_fills(product_id)?;

        History::from_records(product_id, orders, fills)
    }

    fn fetch_orders(&self, product_id: &str) -> Result<Vec<HistoricalOrder>, CoinbaseError> {
        let mut records = Vec::new();
        let mut cursor: Option<String> = None;
        let mut seen_cursors = BTreeSet::new();

        for _ in 0..MAX_PAGES {
            let mut query = vec![
                ("limit", PAGE_SIZE.to_string()),
                ("product_ids", product_id.to_owned()),
                ("product_type", "SPOT".to_owned()),
            ];

            if let Some(value) = &cursor {
                query.push(("cursor", value.clone()));
            }

            let page: OrdersPage = self.get(ORDERS_PATH, &query)?;

            if page.proof_token_required {
                return Err(failure(
                    "Coinbase requires additional authentication for history",
                ));
            }

            if records.len() + page.orders.len() > MAX_RECORDS {
                return Err(failure("order history limit exceeded"));
            }

            records.extend(page.orders);

            cursor = advance_cursor(page.has_next, page.cursor, &mut seen_cursors)?;

            if cursor.is_none() {
                return Ok(records);
            }
        }

        Err(failure("order history page limit exceeded"))
    }

    fn fetch_fills(&self, product_id: &str) -> Result<Vec<HistoricalFill>, CoinbaseError> {
        let mut records = Vec::new();
        let mut cursor: Option<String> = None;
        let mut seen_cursors = BTreeSet::new();

        for _ in 0..MAX_PAGES {
            let mut query = vec![
                ("limit", PAGE_SIZE.to_string()),
                ("product_ids", product_id.to_owned()),
            ];

            if let Some(value) = &cursor {
                query.push(("cursor", value.clone()));
            }

            let page: FillsPage = self.get(FILLS_PATH, &query)?;

            if page.proof_token_required {
                return Err(failure(
                    "Coinbase requires additional authentication for fills",
                ));
            }

            if records.len() + page.fills.len() > MAX_RECORDS {
                return Err(failure("fill history limit exceeded"));
            }

            // Unlike orders, the fills endpoint has no has_next field.
            // Follow its cursor until it is absent or empty.
            let has_next = page.cursor.as_ref().is_some_and(|value| !value.is_empty());

            records.extend(page.fills);

            cursor = advance_cursor(has_next, page.cursor, &mut seen_cursors)?;

            if cursor.is_none() {
                return Ok(records);
            }
        }

        Err(failure("fill history page limit exceeded"))
    }
}

fn advance_cursor(
    has_next: bool,
    cursor: Option<String>,
    seen: &mut BTreeSet<String>,
) -> Result<Option<String>, CoinbaseError> {
    if !has_next {
        return Ok(None);
    }

    let cursor = cursor
        .filter(|value| !value.is_empty() && value.len() <= 4096)
        .ok_or_else(|| failure("missing or invalid history cursor"))?;

    if !seen.insert(cursor.clone()) {
        return Err(failure("repeated history cursor"));
    }

    Ok(Some(cursor))
}

fn failure(message: impl Into<String>) -> CoinbaseError {
    CoinbaseError::new(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_page_does_not_require_a_cursor() {
        let mut seen = BTreeSet::new();

        assert_eq!(advance_cursor(false, None, &mut seen).unwrap(), None);
    }

    #[test]
    fn nonterminal_page_requires_a_cursor() {
        let mut seen = BTreeSet::new();

        assert!(advance_cursor(true, None, &mut seen).is_err());
        assert!(advance_cursor(true, Some(String::new()), &mut seen).is_err());
    }

    #[test]
    fn cursor_cycles_are_rejected() {
        let mut seen = BTreeSet::new();

        advance_cursor(true, Some("a".to_owned()), &mut seen).unwrap();
        advance_cursor(true, Some("b".to_owned()), &mut seen).unwrap();

        assert!(advance_cursor(true, Some("a".to_owned()), &mut seen).is_err());
    }

    #[test]
    fn oversized_cursor_is_rejected() {
        let mut seen = BTreeSet::new();

        assert!(advance_cursor(true, Some("a".repeat(4097)), &mut seen).is_err());
    }
}
