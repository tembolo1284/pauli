//! Restricted Coinbase HTTP session for trading or View-only credentials.
//!
//! No automatic request retries or redirects.
//! Credentials are never included in errors or Debug output.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ed25519_dalek::{Signer, SigningKey};
use pauli_coinbase::reconciliation::order_lookup_path;
use reqwest::blocking::Client;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::transport::{HttpReply, TransportFailure};
use crate::{SubmitError, failure, now_millis};

const HOST: &str = "api.coinbase.com";
const PERMISSIONS: &str = "/api/v3/brokerage/key_permissions";
const HISTORY: &str = "/api/v3/brokerage/orders/historical/batch";
const ORDERS: &str = "/api/v3/brokerage/orders";
const CANCEL: &str = "/api/v3/brokerage/orders/batch_cancel";
const FILLS: &str = "/api/v3/brokerage/orders/historical/fills";
const LOOKUP_PREFIX: &str = "/api/v3/brokerage/orders/historical/";

#[derive(Debug, Clone, Deserialize)]
pub struct TradingKeyInfo {
    pub can_view: bool,
    pub can_trade: bool,
    pub can_transfer: bool,
    pub portfolio_uuid: String,
}

impl TradingKeyInfo {
    pub fn validate(&self) -> Result<(), SubmitError> {
        if !self.can_view || !self.can_trade || self.can_transfer {
            return Err(failure(
                "trading key must have View and Trade, without Transfer",
            ));
        }

        if self.portfolio_uuid.is_empty() {
            return Err(failure("trading key lacks portfolio identity"));
        }

        Ok(())
    }
}

pub(crate) struct TradingSession {
    http: Client,
    key_id: String,
    signing_key: SigningKey,
    read_only: bool,
}

impl TradingSession {
    pub(crate) fn from_env_file(path: impl AsRef<Path>) -> Result<Self, SubmitError> {
        Self::load(path.as_ref(), false)
    }
