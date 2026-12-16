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

    pub(crate) fn readonly_from_env_file(path: &Path) -> Result<Self, SubmitError> {
        Self::load(path, true)
    }

    fn load(path: &Path, read_only: bool) -> Result<Self, SubmitError> {
        let entries =
            dotenvy::from_path_iter(path).map_err(|_| failure("cannot open credential file"))?;

        let mut values = HashMap::new();

        for entry in entries {
            let (name, value) = entry.map_err(|_| failure("cannot parse credential file"))?;

            if values.insert(name, Zeroizing::new(value)).is_some() {
                return Err(failure("duplicate credential variable"));
            }
        }

        let (name_var, secret_var) = if read_only {
            ("COINBASE_API_KEY_NAME", "COINBASE_API_SECRET")
        } else {
            (
                "COINBASE_TRADING_API_KEY_NAME",
                "COINBASE_TRADING_API_SECRET",
            )
        };

        let key_id = values
            .get(name_var)
            .ok_or_else(|| failure(format!("missing {name_var}")))?
            .as_str()
            .to_owned();

        if !valid_key_id(&key_id) {
            return Err(failure("invalid API key identifier"));
        }

        let secret = values
            .get(secret_var)
            .ok_or_else(|| failure(format!("missing {secret_var}")))?;

        let signing_key = parse_secret(secret)?;

        let http = Client::builder()
            .https_only(true)
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .user_agent("pauli-supervised-submit/0.1.0")
            .build()
            .map_err(|_| failure("cannot create trading HTTP client"))?;

        Ok(Self {
            http,
            key_id,
            signing_key,
            read_only,
        })
    }

    pub(crate) fn permissions(&self) -> Result<TradingKeyInfo, SubmitError> {
        let info: TradingKeyInfo = self.get(PERMISSIONS, &[])?;
        if self.read_only {
            if !info.can_view
                || info.can_trade
                || info.can_transfer
                || info.portfolio_uuid.is_empty()
            {
                return Err(failure("expected a portfolio-scoped View-only key"));
            }
        } else {
            info.validate()?;
        }
        Ok(info)
    }

    pub(crate) fn ensure_no_open_orders(&self) -> Result<(), SubmitError> {
        #[derive(Deserialize)]
        struct Probe {
            orders: Vec<Value>,
            has_next: bool,
        }

        let query = vec![
            ("limit", "1".to_owned()),
            ("order_status", "OPEN".to_owned()),
            ("order_status", "PENDING".to_owned()),
            ("order_status", "QUEUED".to_owned()),
            ("order_status", "CANCEL_QUEUED".to_owned()),
        ];

        let probe: Probe = self.get(HISTORY, &query)?;

        if !probe.orders.is_empty() || probe.has_next {
            return Err(failure(
                "supervised pilot requires no existing open destination orders",
            ));
        }

        Ok(())
    }

    pub(crate) fn lookup_order(&self, order_id: &str) -> Result<Value, SubmitError> {
        let path = order_lookup_path(order_id).map_err(|error| failure(error.to_string()))?;
        self.get(&path, &[])
    }

    pub(crate) fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<T, SubmitError> {
        let token = Zeroizing::new(self.token("GET", path)?);

        let response = self
            .http
            .get(format!("https://{HOST}{path}"))
            .query(query)
            .bearer_auth(token.as_str())
            .send()
            .map_err(|_| failure("trading-key read failed"))?;

        let status = response.status();

        if !status.is_success() {
            return Err(failure(format!(
                "trading-key read returned HTTP {}",
                status.as_u16()
            )));
        }

        let mut body = Zeroizing::new(Vec::new());

        response
            .take(1_048_577)
            .read_to_end(&mut body)
            .map_err(|_| failure("cannot read trading-key response"))?;

        if body.len() > 1_048_576 {
            return Err(failure("trading-key response exceeds size limit"));
        }

        serde_json::from_slice(&body).map_err(|_| failure("invalid trading-key response schema"))
    }

    pub(crate) fn submit_order(&self, payload: &Value) -> Result<HttpReply, TransportFailure> {
        self.post(ORDERS, payload)
    }

    pub(crate) fn cancel_order(&self, order_id: &str) -> Result<HttpReply, TransportFailure> {
        order_lookup_path(order_id).map_err(|_| TransportFailure::Connection)?;
        self.post(CANCEL, &json!({"order_ids": [order_id]}))
    }

    fn post(&self, path: &str, payload: &Value) -> Result<HttpReply, TransportFailure> {
        if self.read_only {
            return Err(TransportFailure::Connection);
        }

        let body = serde_json::to_vec(payload).map_err(|_| TransportFailure::Connection)?;

        if body.len() > 16_384 {
            return Err(TransportFailure::Connection);
        }

        let token = Zeroizing::new(
            self.token("POST", path)
                .map_err(|_| TransportFailure::Connection)?,
        );

        let response = self
            .http
            .post(format!("https://{HOST}{path}"))
            .bearer_auth(token.as_str())
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .body(body)
            .send()
            .map_err(|error| {
                if error.is_timeout() {
                    TransportFailure::Timeout
                } else {
                    TransportFailure::Connection
                }
            })?;

        let status = response.status().as_u16();
        let mut body = Vec::new();

        response
            .take(65_537)
            .read_to_end(&mut body)
            .map_err(|_| TransportFailure::ResponseRead)?;

        if body.len() > 65_536 {
            return Err(TransportFailure::ResponseRead);
        }

        Ok(HttpReply { status, body })
    }

    fn token(&self, method: &str, path: &str) -> Result<String, SubmitError> {
        if !allowed_request(method, path) || (self.read_only && method != "GET") {
            return Err(failure("unsupported trading-key request"));
        }

        let now = now_millis()? / 1_000;
        let mut nonce = [0_u8; 32];

        getrandom::getrandom(&mut nonce).map_err(|_| failure("cannot generate trading nonce"))?;

        let header = json!({
            "alg": "EdDSA",
            "typ": "JWT",
            "kid": self.key_id,
            "nonce": URL_SAFE_NO_PAD.encode(nonce)
        });

        let claims = json!({
            "sub": self.key_id,
            "iss": "cdp",
            "nbf": now,
            "exp": now.checked_add(120)
                .ok_or_else(|| failure("JWT expiry overflow"))?,
            "uri": format!("{method} {HOST}{path}")
        });

        let message = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(
                serde_json::to_vec(&header).map_err(|_| failure("cannot encode JWT header"))?
            ),
            URL_SAFE_NO_PAD.encode(
                serde_json::to_vec(&claims).map_err(|_| failure("cannot encode JWT claims"))?
            ),
        );

        let signature = self.signing_key.sign(message.as_bytes());

        Ok(format!(
            "{message}.{}",
            URL_SAFE_NO_PAD.encode(signature.to_bytes())
        ))
    }
}

fn allowed_request(method: &str, path: &str) -> bool {
    match method {
        "GET" => {
            matches!(path, PERMISSIONS | HISTORY | FILLS)
                || path
                    .strip_prefix(LOOKUP_PREFIX)
                    .is_some_and(|id| order_lookup_path(id).is_ok())
        }
        "POST" => matches!(path, ORDERS | CANCEL),
        _ => false,
    }
}

fn valid_key_id(value: &str) -> bool {
    let component = |part: &str| {
        !part.is_empty()
            && part.len() <= 128
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    };

    if component(value) {
        return true;
    }

    let parts: Vec<_> = value.split('/').collect();

    parts.len() == 4
        && parts[0] == "organizations"
        && parts[2] == "apiKeys"
        && component(parts[1])
        && component(parts[3])
}

fn parse_secret(value: &str) -> Result<SigningKey, SubmitError> {
    if value.len() > 256 {
        return Err(failure("unexpected trading secret format"));
    }

    let compact = Zeroizing::new(
        value
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>(),
    );

    let bytes = Zeroizing::new(
        STANDARD
            .decode(compact.as_bytes())
            .map_err(|_| failure("trading secret must be standard base64"))?,
    );

    match bytes.len() {
        32 => {
            let mut seed = Zeroizing::new([0_u8; 32]);
            seed.copy_from_slice(&bytes);
            Ok(SigningKey::from_bytes(&seed))
        }
        64 => {
            let mut pair = Zeroizing::new([0_u8; 64]);
            pair.copy_from_slice(&bytes);

            SigningKey::from_keypair_bytes(&pair).map_err(|_| failure("invalid trading key pair"))
        }
        _ => Err(failure("trading secret must decode to 32 or 64 bytes")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_exposes_only_required_paths() {
        assert!(allowed_request("POST", ORDERS));
        assert!(allowed_request("GET", PERMISSIONS));

        assert!(!allowed_request(
            "POST",
            "/api/v3/brokerage/portfolios/move_funds"
        ));
        assert!(allowed_request("POST", CANCEL));
        assert!(allowed_request(
            "GET",
            &format!("{LOOKUP_PREFIX}venue-order-1")
        ));
        assert!(!allowed_request(
            "GET",
            &format!("{LOOKUP_PREFIX}../accounts")
        ));
        assert!(!allowed_request(
            "GET",
            &format!("{LOOKUP_PREFIX}order?x=1")
        ));
        assert!(allowed_request("GET", FILLS));
        assert!(!allowed_request("POST", FILLS));
        assert!(!allowed_request(
            "POST",
            &format!("{LOOKUP_PREFIX}venue-order-1")
        ));
        assert!(!allowed_request("DELETE", ORDERS));
    }

    #[test]
    fn trading_permissions_require_both_view_and_trade() {
        for (can_view, can_trade, can_transfer) in [
            (true, false, false),
            (false, true, false),
            (true, true, true),
        ] {
            assert!(
                TradingKeyInfo {
                    can_view,
                    can_trade,
                    can_transfer,
                    portfolio_uuid: "portfolio".to_owned(),
                }
                .validate()
                .is_err()
            );
        }
    }
}
