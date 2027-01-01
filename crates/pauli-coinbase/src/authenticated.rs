//! Coinbase account reads and order preview using Ed25519.
//!
//! Credentials are loaded from an explicitly selected dotenv file.
//! Process environment variables are not modified.
//!
//! Supports standard-base64 Ed25519 seeds and seed/public-key pairs.
//!
//! The only POST operation exposed is order preview.
//! No order creation, cancellation or transfer methods are exposed.

use std::collections::{BTreeSet, HashMap};
use std::io::Read;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ed25519_dalek::{Signer, SigningKey};
use reqwest::blocking::{Client, Response};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::{CoinbaseError, parse_increment, validate_product_id};

const HOST: &str = "api.coinbase.com";
const ACCOUNTS_PATH: &str = "/api/v3/brokerage/accounts";
const PERMISSIONS_PATH: &str = "/api/v3/brokerage/key_permissions";
const ORDERS_PATH: &str = "/api/v3/brokerage/orders/historical/batch";
const FILLS_PATH: &str = "/api/v3/brokerage/orders/historical/fills";
const PREVIEW_PATH: &str = "/api/v3/brokerage/orders/preview";

const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_PAGES: usize = 100;
const MAX_ACCOUNTS: usize = 25_000;

pub mod eth;
pub mod ioc;
pub mod market_buy;
pub mod sell;
pub mod sized_sell;

pub struct ReadOnlyClient {
    http: Client,
    key_name: String,
    signing_key: SigningKey,
}

#[derive(Debug, Deserialize)]
pub struct KeyPermissions {
    pub can_view: bool,
    pub can_trade: bool,
    pub can_transfer: bool,
}

impl KeyPermissions {
    pub fn validate_read_only(&self) -> Result<(), CoinbaseError> {
        if !self.can_view {
            return Err(failure("API key does not have View permission"));
        }

        if self.can_trade || self.can_transfer {
            return Err(failure(
                "expected a View-only key; disable Trade and Transfer",
            ));
        }

        Ok(())
    }
}

#[derive(Debug, Deserialize)]
pub struct Balance {
    pub value: String,
    pub currency: String,
}

#[derive(Debug, Deserialize)]
pub struct Account {
    pub uuid: String,
    pub currency: String,
    pub available_balance: Balance,
    pub hold: Balance,
}

#[derive(Deserialize)]
struct AccountsPage {
    accounts: Vec<Account>,
    has_next: bool,
    cursor: Option<String>,
}

/// Restricted preview shape. Fields are private so construction goes
/// through validation.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewRequest {
    product_id: String,
    side: String,
    retail_portfolio_id: String,
    order_configuration: PreviewConfiguration,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewConfiguration {
    limit_limit_gtc: PreviewLimit,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewLimit {
    base_size: String,
    limit_price: String,
    post_only: bool,
}

impl PreviewRequest {
    /// Converts the existing prepared order payload into a preview.
    ///
    /// client_order_id is validated and removed because preview does
    /// not create a destination order.
    pub fn from_order_payload(mut payload: Value) -> Result<Self, CoinbaseError> {
        let object = payload
            .as_object_mut()
            .ok_or_else(|| failure("expected an order payload object"))?;

        let client_id = object
            .remove("client_order_id")
            .ok_or_else(|| failure("order payload lacks client order ID"))?;

        let client_id = client_id
            .as_str()
            .ok_or_else(|| failure("client order ID must be a string"))?;

        pauli_core::ClientOrderId::new(client_id)
            .map_err(|_| failure("invalid client order ID"))?;

        let request: Self = serde_json::from_value(payload)
            .map_err(|_| failure("unsupported preview payload shape"))?;

        validate_product_id(&request.product_id)?;

        if !matches!(request.side.as_str(), "BUY" | "SELL") {
            return Err(failure("unsupported preview side"));
        }

        if !valid_portfolio_id(&request.retail_portfolio_id) {
            return Err(failure("invalid preview portfolio ID"));
        }

        let limit = &request.order_configuration.limit_limit_gtc;

        parse_increment(&limit.base_size)
            .map_err(|_| failure("invalid positive preview base size"))?;

        parse_increment(&limit.limit_price)
            .map_err(|_| failure("invalid positive preview limit price"))?;

        Ok(request)
    }
}

/// Selected preview response fields.
///
/// Errors and warnings are required. Their absence must not silently
/// become an empty list.
#[derive(Debug, Serialize, Deserialize)]
pub struct OrderPreview {
    pub errs: Vec<String>,
    pub warning: Vec<String>,
    pub preview_id: Option<String>,
    pub order_total: Option<String>,
    pub commission_total: Option<String>,
}

impl OrderPreview {
    /// Reports a preview without explicit errors or warnings.
    ///
    /// This does not authorize submission or reserve funds.
    pub fn has_clean_preview(&self) -> bool {
        self.errs.is_empty()
            && self.warning.is_empty()
            && self
                .preview_id
                .as_ref()
                .is_some_and(|value| !value.trim().is_empty())
    }
}

/// A distinct BTC-USD post-only buy preview request. There is no client
/// order ID, submission conversion, or deserialization entry point.
#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct PassivePreviewRequest(PreviewRequest);

impl PassivePreviewRequest {
    pub fn new(
        spec: &pauli_core::instrument::InstrumentSpec,
        quantity: pauli_core::Quantity,
        price: pauli_core::PriceTicks,
        portfolio: &str,
    ) -> Result<Self, CoinbaseError> {
        if spec.id().as_str() != "CRYPTO:SPOT:BTC:USD"
            || spec.destination_symbol() != "BTC-USD"
            || quantity.lots() < spec.minimum_quantity().lots()
            || !valid_portfolio_id(portfolio)
        {
            return Err(failure("expected scoped BTC-USD passive buy preview"));
        }
        Ok(Self(PreviewRequest {
            product_id: "BTC-USD".to_owned(),
            side: "BUY".to_owned(),
            retail_portfolio_id: portfolio.to_owned(),
            order_configuration: PreviewConfiguration {
                limit_limit_gtc: PreviewLimit {
                    base_size: spec.format_quantity(quantity),
                    limit_price: spec.format_price(price),
                    post_only: true,
                },
            },
        }))
    }
}

/// Preserve decimals from JSON strings or numbers without floating point.
#[derive(Debug, Serialize, Deserialize)]
pub struct PassivePreviewResponse {
    #[serde(flatten)]
    pub preview: OrderPreview,

    #[serde(default, deserialize_with = "ioc::decimal_text")]
    pub base_size: Option<String>,

    #[serde(default, deserialize_with = "ioc::decimal_text")]
    pub est_average_filled_price: Option<String>,
}

impl ReadOnlyClient {
    pub fn preview_passive_buy(
        &self,
        request: &PassivePreviewRequest,
    ) -> Result<PassivePreviewResponse, CoinbaseError> {
        self.post_preview(&request.0.retail_portfolio_id, request)
    }

    pub fn from_env_file(path: impl AsRef<Path>) -> Result<Self, CoinbaseError> {
        let entries =
            dotenvy::from_path_iter(path).map_err(|_| failure("cannot open credential file"))?;

        let mut values = HashMap::new();

        for entry in entries {
            let (name, value) = entry.map_err(|_| failure("cannot parse credential file"))?;

            if values.insert(name, Zeroizing::new(value)).is_some() {
                return Err(failure("duplicate variable in credential file"));
            }
        }

        let key_name = values
            .get("COINBASE_API_KEY_NAME")
            .ok_or_else(|| failure("missing COINBASE_API_KEY_NAME"))?
            .as_str()
            .to_owned();

        let secret = values
            .get("COINBASE_API_SECRET")
            .ok_or_else(|| failure("missing COINBASE_API_SECRET"))?;

        validate_key_name(&key_name)?;
        let signing_key = parse_secret(secret.as_str())?;

        let http = Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("pauli-coinbase/0.1.0")
            .build()
            .map_err(|_| failure("cannot create HTTP client"))?;

        Ok(Self {
            http,
            key_name,
            signing_key,
        })
    }

    pub fn key_permissions(&self) -> Result<KeyPermissions, CoinbaseError> {
        self.get(PERMISSIONS_PATH, &[])
    }

    pub fn accounts(&self) -> Result<Vec<Account>, CoinbaseError> {
        self.key_permissions()?.validate_read_only()?;

        let mut accounts = Vec::new();
        let mut cursor: Option<String> = None;
        let mut seen_cursors = BTreeSet::new();
        let mut seen_accounts = BTreeSet::new();

        for _ in 0..MAX_PAGES {
            let mut query = vec![("limit", "250".to_owned())];

            if let Some(value) = &cursor {
                query.push(("cursor", value.clone()));
            }

            let page: AccountsPage = self.get(ACCOUNTS_PATH, &query)?;

            if accounts.len() + page.accounts.len() > MAX_ACCOUNTS {
                return Err(failure("account count limit exceeded"));
            }

            for account in page.accounts {
                if account.uuid.is_empty() || !seen_accounts.insert(account.uuid.clone()) {
                    return Err(failure("missing or repeated account identifier"));
                }

                if account.currency != account.available_balance.currency
                    || account.currency != account.hold.currency
                {
                    return Err(failure("account balance currency mismatch"));
                }

                accounts.push(account);
            }

            if !page.has_next {
                return Ok(accounts);
            }

            let next = page
                .cursor
                .filter(|value| !value.is_empty() && value.len() <= 4096)
                .ok_or_else(|| failure("missing or invalid next cursor"))?;

            if !seen_cursors.insert(next.clone()) {
                return Err(failure("repeated pagination cursor"));
            }

            cursor = Some(next);
        }

        Err(failure("account pagination limit exceeded"))
    }

    /// Requests a venue preview, never order creation.
    ///
    /// Local balance checks can independently reject the proposed order.
    /// Preview is useful for observing venue validation in that case.
    pub fn preview_order(&self, request: &PreviewRequest) -> Result<OrderPreview, CoinbaseError> {
        self.post_preview(&request.retail_portfolio_id, request)
    }

    fn post_preview<T: DeserializeOwned>(
        &self,
        portfolio: &str,
        request: &impl Serialize,
    ) -> Result<T, CoinbaseError> {
        let permissions: crate::snapshots::PortfolioPermissions =
            self.get(PERMISSIONS_PATH, &[])?;

        permissions.validate_read_only()?;

        if permissions.portfolio_uuid != portfolio {
            return Err(failure("preview portfolio differs from API key scope"));
        }

        let body =
            serde_json::to_vec(request).map_err(|_| failure("cannot encode preview request"))?;

        if body.len() > 16 * 1024 {
            return Err(failure("preview request exceeds size limit"));
        }

        let token = Zeroizing::new(self.token("POST", PREVIEW_PATH)?);

        let response = self
            .http
            .post(format!("https://{HOST}{PREVIEW_PATH}"))
            .bearer_auth(token.as_str())
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .body(body)
            .send()
            .map_err(|_| failure("order preview HTTP request failed"))?;

        decode_response(response)
    }

    pub(crate) fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<T, CoinbaseError> {
        if !allowed_request("GET", path) {
            return Err(failure("unsupported authenticated endpoint"));
        }

        let token = Zeroizing::new(self.token("GET", path)?);

        let response = self
            .http
            .get(format!("https://{HOST}{path}"))
            .query(query)
            .bearer_auth(token.as_str())
            .header("Accept", "application/json")
            .send()
            .map_err(|_| failure("authenticated HTTP request failed"))?;

        decode_response(response)
    }

    fn token(&self, method: &str, path: &str) -> Result<String, CoinbaseError> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| failure("system clock is before Unix epoch"))?
            .as_secs();

        let mut random = [0_u8; 32];

        getrandom::getrandom(&mut random)
            .map_err(|_| failure("cannot obtain secure random bytes"))?;

        sign_token(
            &self.key_name,
            &self.signing_key,
            method,
            path,
            now,
            &URL_SAFE_NO_PAD.encode(random),
        )
    }
}

fn decode_response<T: DeserializeOwned>(response: Response) -> Result<T, CoinbaseError> {
    let status = response.status();

    if !status.is_success() {
        return Err(failure(format!(
            "Coinbase returned HTTP {}",
            status.as_u16()
        )));
    }

    let mut body = Zeroizing::new(Vec::new());

    response
        .take((MAX_RESPONSE_BYTES + 1) as u64)
        .read_to_end(&mut body)
        .map_err(|_| failure("cannot read authenticated response"))?;

    if body.len() > MAX_RESPONSE_BYTES {
        return Err(failure("authenticated response exceeds size limit"));
    }

    serde_json::from_slice(body.as_slice())
        .map_err(|_| failure("invalid authenticated response schema"))
}

fn allowed_request(method: &str, path: &str) -> bool {
    match method {
        "GET" => {
            matches!(
                path,
                ACCOUNTS_PATH | PERMISSIONS_PATH | ORDERS_PATH | FILLS_PATH
            ) || crate::reconciliation::is_order_lookup_path(path)
        }
        "POST" => path == PREVIEW_PATH,
        _ => false,
    }
}

fn validate_key_name(value: &str) -> Result<(), CoinbaseError> {
    if valid_component(value) {
        return Ok(());
    }

    let parts: Vec<_> = value.split('/').collect();

    if parts.len() == 4
        && parts[0] == "organizations"
        && parts[2] == "apiKeys"
        && valid_component(parts[1])
        && valid_component(parts[3])
    {
        return Ok(());
    }

    Err(failure(
        "expected a standalone API key ID or organizations/ORG/apiKeys/KEY",
    ))
}

fn valid_component(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn valid_portfolio_id(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_digit() || matches!(byte, b'a'..=b'f')
            }
        })
}

fn parse_secret(value: &str) -> Result<SigningKey, CoinbaseError> {
    if value.len() > 256 {
        return Err(failure("unexpected Ed25519 secret format"));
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
            .map_err(|_| failure("Ed25519 secret must be standard base64"))?,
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

            SigningKey::from_keypair_bytes(&pair).map_err(|_| failure("invalid Ed25519 key pair"))
        }
        _ => Err(failure("Ed25519 secret must decode to 32 or 64 bytes")),
    }
}

fn sign_token(
    key_name: &str,
    key: &SigningKey,
    method: &str,
    path: &str,
    now: u64,
    nonce: &str,
) -> Result<String, CoinbaseError> {
    if !allowed_request(method, path) {
        return Err(failure("unsupported authenticated request"));
    }

    let expires = now
        .checked_add(120)
        .ok_or_else(|| failure("token timestamp overflow"))?;

    let header = json!({
        "alg": "EdDSA",
        "typ": "JWT",
        "kid": key_name,
        "nonce": nonce,
    });

    let claims = json!({
        "sub": key_name,
        "iss": "cdp",
        "nbf": now,
        "exp": expires,
        "uri": format!("{method} {HOST}{path}"),
    });

    let header = serde_json::to_vec(&header).map_err(|_| failure("cannot encode token header"))?;

    let claims = serde_json::to_vec(&claims).map_err(|_| failure("cannot encode token claims"))?;

    let message = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(header),
        URL_SAFE_NO_PAD.encode(claims),
    );

    let signature = key.sign(message.as_bytes());

    Ok(format!(
        "{message}.{}",
        URL_SAFE_NO_PAD.encode(signature.to_bytes()),
    ))
}

fn failure(message: impl Into<String>) -> CoinbaseError {
    CoinbaseError::new(message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signature, Verifier};

    #[test]
    fn standalone_key_id_is_accepted() {
        assert!(validate_key_name("12345678-1234-1234-1234-123456789abc").is_ok());
    }

    #[test]
    fn qualified_key_id_is_accepted() {
        assert!(validate_key_name("organizations/test-org/apiKeys/test-key").is_ok());
    }

    #[test]
    fn malformed_key_identifiers_are_rejected() {
        for value in [
            "",
            " ",
            "key with spaces",
            "key\nvalue",
            "organizations//apiKeys/key",
            "organizations/org/apiKeys/",
            "organizations/org/incorrect/key",
            "organizations/org/apiKeys/key/extra",
        ] {
            assert!(validate_key_name(value).is_err());
        }

        assert!(validate_key_name(&"a".repeat(129)).is_err());
    }

    #[test]
    fn generated_tokens_have_valid_signatures_and_method_specific_claims() {
        let key = SigningKey::from_bytes(&[7_u8; 32]);
        let key_id = "12345678-1234-1234-1234-123456789abc";

        for (method, path) in [("GET", ACCOUNTS_PATH), ("POST", PREVIEW_PATH)] {
            let token = sign_token(key_id, &key, method, path, 1_000, "test-nonce").unwrap();

            let parts: Vec<_> = token.split('.').collect();
            assert_eq!(parts.len(), 3);

            let message = format!("{}.{}", parts[0], parts[1]);
            let signature_bytes = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
            let signature = Signature::from_slice(&signature_bytes).unwrap();

            key.verifying_key()
                .verify(message.as_bytes(), &signature)
                .unwrap();

            let header: Value =
                serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[0]).unwrap()).unwrap();

            let claims: Value =
                serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();

            assert_eq!(header["alg"], "EdDSA");
            assert_eq!(header["kid"], key_id);
            assert_eq!(header["nonce"], "test-nonce");
            assert_eq!(claims["sub"], key_id);
            assert_eq!(claims["iss"], "cdp");
            assert_eq!(claims["nbf"], 1_000);
            assert_eq!(claims["exp"], 1_120);
            assert_eq!(claims["uri"], format!("{method} api.coinbase.com{path}"));
        }
    }

    #[test]
    fn raw_seed_and_keypair_decode_to_same_key() {
        let key = SigningKey::from_bytes(&[9_u8; 32]);

        for encoded in [
            STANDARD.encode(key.to_bytes()),
            STANDARD.encode(key.to_keypair_bytes()),
        ] {
            let parsed = parse_secret(&encoded).unwrap();
            assert_eq!(parsed.verifying_key(), key.verifying_key());
        }
    }

    #[test]
    fn malformed_secret_is_rejected_without_echoing_it() {
        let secret = "THIS_IS_NOT_A_VALID_SECRET";

        let error = match parse_secret(secret) {
            Ok(_) => panic!("invalid secret accepted"),
            Err(error) => error,
        };

        assert!(!error.to_string().contains(secret));
    }

    #[test]
    fn inconsistent_keypair_is_rejected() {
        let key = SigningKey::from_bytes(&[9_u8; 32]);
        let mut pair = key.to_keypair_bytes();
        pair[63] ^= 1;

        assert!(parse_secret(&STANDARD.encode(pair)).is_err());
    }

    #[test]
    fn elevated_permissions_are_rejected() {
        for (can_view, can_trade, can_transfer) in [
            (false, false, false),
            (true, true, false),
            (true, false, true),
        ] {
            assert!(
                KeyPermissions {
                    can_view,
                    can_trade,
                    can_transfer,
                }
                .validate_read_only()
                .is_err()
            );
        }

        assert!(
            KeyPermissions {
                can_view: true,
                can_trade: false,
                can_transfer: false,
            }
            .validate_read_only()
            .is_ok()
        );
    }

    #[test]
    fn order_creation_and_cancellation_are_not_allowed() {
        assert!(!allowed_request("POST", "/api/v3/brokerage/orders"));
        assert!(!allowed_request(
            "POST",
            "/api/v3/brokerage/orders/batch_cancel"
        ));
        assert!(!allowed_request("GET", PREVIEW_PATH));
        assert!(!allowed_request("DELETE", ACCOUNTS_PATH));
        assert!(allowed_request("POST", PREVIEW_PATH));
    }
}
