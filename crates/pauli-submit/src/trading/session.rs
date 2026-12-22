//! Restricted Coinbase HTTP session.
//!
//! This transport supports supervised execution and authenticated
//! read-only inspection.
//!
//! Requests are never automatically retried or redirected.
//! Order-management POST requests are forbidden for View-only
//! sessions.
//!
//! Credentials, JWTs and raw response bodies are excluded from
//! diagnostic errors.

use std::io::Read;
use std::path::Path;
use std::time::Duration;

use reqwest::blocking::Client;
use serde::de::DeserializeOwned;
use serde_json::Value;
use zeroize::Zeroizing;

use super::credentials::Credentials;
use super::endpoints::{HOST, endpoint_name};
use super::signing::sign_request;

use crate::transport::{HttpReply, TransportFailure};
use crate::{SubmitError, failure};

const CONNECT_TIMEOUT_SECONDS: u64 = 5;
const REQUEST_TIMEOUT_SECONDS: u64 = 15;

const MAX_READ_RESPONSE_BYTES: usize = 1_048_576;
const MAX_POST_REQUEST_BYTES: usize = 16_384;
const MAX_POST_RESPONSE_BYTES: usize = 65_536;

/// Restricted authenticated Coinbase HTTP session.
///
/// The session owns validated signing credentials.
///
/// Its credential class cannot be modified after construction.
/// This structure deliberately does not implement Debug.
pub(crate) struct TradingSession {
    http: Client,
    credentials: Credentials,
    read_only: bool,
}

impl TradingSession {
    /// Construct a session using trading credential variables.
    ///
    /// Venue permissions must be verified separately before
    /// performing supervised execution.
    pub(crate) fn from_env_file(
        path: impl AsRef<Path>,
    ) -> Result<Self, SubmitError> {
        Self::load(path.as_ref(), false)
    }

    /// Construct a restricted session using View-only credential
    /// variables.
    ///
    /// This session cannot transmit order-management POST
    /// requests.
    pub(crate) fn readonly_from_env_file(
        path: &Path,
    ) -> Result<Self, SubmitError> {
        Self::load(path, true)
    }

    fn load(
        path: &Path,
        read_only: bool,
    ) -> Result<Self, SubmitError> {
        let credentials =
            Credentials::load(path, read_only)?;

        let http = Client::builder()
            .https_only(true)
            .connect_timeout(Duration::from_secs(
                CONNECT_TIMEOUT_SECONDS,
            ))
            .timeout(Duration::from_secs(
                REQUEST_TIMEOUT_SECONDS,
            ))
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .user_agent("pauli-supervised-submit/0.1.0")
            .build()
            .map_err(|_| {
                failure("cannot create trading HTTP client")
            })?;

        Ok(Self {
            http,
            credentials,
            read_only,
        })
    }

    /// Return the credential class selected during construction.
    pub(super) fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Perform one authorized authenticated GET request.
    ///
    /// No request retries are performed. HTTP failures and invalid
    /// response schemas are returned to the caller.
    ///
    /// Diagnostic messages contain only fixed endpoint labels,
    /// credential classes and HTTP status codes.
    pub(crate) fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<T, SubmitError> {
        let token = sign_request(
            &self.credentials,
            "GET",
            path,
            self.read_only,
        )?;

        let scope = if self.read_only {
            "View-only key"
        } else {
            "Trading key"
        };

        let endpoint = endpoint_name(path);

        let response = self
            .http
            .get(format!("https://{HOST}{path}"))
            .query(query)
            .bearer_auth(token.as_str())
            .send()
            .map_err(|error| {
                if error.is_timeout() {
                    failure(format!(
                        "{scope} GET {endpoint} timed out"
                    ))
                } else {
                    failure(format!(
                        "{scope} GET {endpoint} transport failed"
                    ))
                }
            })?;

        let status = response.status();

        if !status.is_success() {
            return Err(failure(format!(
                "{scope} GET {endpoint} returned HTTP {}",
                status.as_u16()
            )));
        }

        let mut body = Zeroizing::new(Vec::new());

        response
            .take((MAX_READ_RESPONSE_BYTES + 1) as u64)
            .read_to_end(&mut body)
            .map_err(|_| {
                failure(format!(
                    "cannot read {scope} GET {endpoint} response"
                ))
            })?;

        if body.len() > MAX_READ_RESPONSE_BYTES {
            return Err(failure(format!(
                "{scope} GET {endpoint} response exceeds size limit"
            )));
        }

        serde_json::from_slice(&body).map_err(|_| {
            failure(format!(
                "invalid {scope} GET {endpoint} response schema"
            ))
        })
    }

    /// Perform one authorized order-management POST request.
    ///
    /// The caller must already have completed durable claim and
    /// approval checks.
    ///
    /// This function never automatically retries a request.
    /// A timeout or connection failure must not be interpreted
    /// as evidence that the venue did not receive the request.
    ///
    /// Successful HTTP transmission does not itself indicate
    /// acceptance or execution of an order.
    pub(super) fn post(
        &self,
        path: &str,
        payload: &Value,
    ) -> Result<HttpReply, TransportFailure> {
        if self.read_only {
            return Err(TransportFailure::Connection);
        }

        let body = serde_json::to_vec(payload)
            .map_err(|_| TransportFailure::Connection)?;

        if body.len() > MAX_POST_REQUEST_BYTES {
            return Err(TransportFailure::Connection);
        }

        let token = sign_request(
            &self.credentials,
            "POST",
            path,
            self.read_only,
        )
        .map_err(|_| TransportFailure::Connection)?;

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
            .take((MAX_POST_RESPONSE_BYTES + 1) as u64)
            .read_to_end(&mut body)
            .map_err(|_| TransportFailure::ResponseRead)?;

        if body.len() > MAX_POST_RESPONSE_BYTES {
            return Err(TransportFailure::ResponseRead);
        }

        Ok(HttpReply {
            status,
            body,
        })
    }
}
