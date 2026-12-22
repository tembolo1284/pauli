//! Versioned handoff identifiers and
//! exact decimal fields.

use std::error::Error;

use pauli_submit::plan::PlanMode;

use serde::Serialize;
use serde_json::{Value, json};

use super::storage;

#[derive(Debug, Serialize)]
pub struct Scope {
    pub mode: PlanMode,

    pub portfolio_id: String,
    pub product_id: String,

    pub client_order_id: String,
    pub venue_order_id: String,
}

impl Scope {
    pub fn export_id(
        &self,
    ) -> Result<String, Box<dyn Error>> {
        storage::hash(
            &json!([
                "pauli-execution-export-v1",
                self.mode,
                "coinbase-spot",
                self.portfolio_id,
                self.client_order_id,
                self.venue_order_id
            ]),
        )
    }

    pub fn execution_id(
        &self,
        entry: &str,
    ) -> Result<String, Box<dyn Error>> {
        storage::hash(
            &json!([
                "pauli-execution-entry-v1",
                self.mode,
                "coinbase-spot",
                self.portfolio_id,
                self.venue_order_id,
                entry
            ]),
        )
    }
}

#[derive(Debug, Serialize)]
pub struct Execution {
    pub execution_id: String,

    pub entry_id: String,
    pub trade_id: String,
    pub trade_time: String,

    pub base_size: String,
    pub price: String,
    pub gross_quote: String,

    pub commission_reported: String,

    // Denomination is not independently
    // established by this handoff.
    pub commission_currency: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Totals {
    pub execution_count: usize,

    pub filled_base: String,
    pub gross_quote: String,
    pub commission_reported: String,
}

pub fn envelope(
    body: Value,
) -> Result<Value, Box<dyn Error>> {
    Ok(json!({
        "schema": "pauli.execution-export.v1",

        "body_sha256":
            storage::hash(&body)?,

        "body": body
    }))
}
