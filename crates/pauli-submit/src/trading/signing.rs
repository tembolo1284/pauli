//! Coinbase Ed25519 request authentication.
//!
//! Authentication tokens are generated per request.
//! Tokens are never logged or included in diagnostic output.
//!
//! Signing is restricted to explicitly authorized HTTP methods
//! and endpoint paths.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::Signer;
use serde_json::json;
use zeroize::Zeroizing;

use super::credentials::Credentials;
use super::endpoints::{HOST, allowed_request};

use crate::{SubmitError, failure, now_millis};

const TOKEN_LIFETIME_SECONDS: u64 = 120;
const NONCE_LENGTH: usize = 32;

/// Generate a signed JWT for an authorized Coinbase request.
///
/// View-only sessions cannot authenticate order-management POST
/// requests through this transport.
///
/// The method and endpoint path are bound into the JWT URI claim.
/// Query parameters are not included in the signed URI.
pub(super) fn sign_request(
    credentials: &Credentials,
    method: &str,
    path: &str,
    read_only: bool,
) -> Result<Zeroizing<String>, SubmitError> {
    if !allowed_request(method, path)
        || (read_only && method != "GET")
    {
        return Err(failure("unsupported trading-key request"));
    }

    let now = now_millis()? / 1_000;

    let expiry = now
        .checked_add(TOKEN_LIFETIME_SECONDS)
        .ok_or_else(|| failure("JWT expiry overflow"))?;

    let mut nonce = [0_u8; NONCE_LENGTH];

    getrandom::getrandom(&mut nonce)
        .map_err(|_| failure("cannot generate trading nonce"))?;

    let header = json!({
        "alg": "EdDSA",
        "typ": "JWT",
        "kid": credentials.key_id,
        "nonce": URL_SAFE_NO_PAD.encode(nonce)
    });

    let claims = json!({
        "sub": credentials.key_id,
        "iss": "cdp",
        "nbf": now,
        "exp": expiry,
        "uri": format!("{method} {HOST}{path}")
    });

    let encoded_header = URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&header)
            .map_err(|_| failure("cannot encode JWT header"))?,
    );

    let encoded_claims = URL_SAFE_NO_PAD.encode(
        serde_json::to_vec(&claims)
            .map_err(|_| failure("cannot encode JWT claims"))?,
    );

    let message = Zeroizing::new(format!(
        "{encoded_header}.{encoded_claims}"
    ));

    let signature = credentials
        .signing_key
        .sign(message.as_bytes());

    let encoded_signature =
        URL_SAFE_NO_PAD.encode(signature.to_bytes());

    Ok(Zeroizing::new(format!(
        "{}.{encoded_signature}",
        message.as_str()
    )))
}
