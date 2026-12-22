//! Coinbase credential loading and validation.
//!
//! Credentials are never included in diagnostic output.
//! Secret material is zeroized where supported.
//!
//! Both standalone and organization-scoped API key identifiers
//! are supported.

use std::collections::HashMap;
use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::SigningKey;
use zeroize::Zeroizing;

use crate::{SubmitError, failure};

/// Validated credentials for a restricted Coinbase session.
///
/// Intentionally does not implement Debug or Display.
pub(super) struct Credentials {
    pub(super) key_id: String,
    pub(super) signing_key: SigningKey,
}

impl Credentials {
    /// Load either View-only or trading credentials from a local
    /// environment file.
    ///
    /// Loading credentials does not perform network requests or
    /// establish venue permissions.
    pub(super) fn load(
        path: &Path,
        read_only: bool,
    ) -> Result<Self, SubmitError> {
        let entries = dotenvy::from_path_iter(path)
            .map_err(|_| failure("cannot open credential file"))?;

        let mut values = HashMap::new();

        for entry in entries {
            let (name, value) = entry
                .map_err(|_| failure("cannot parse credential file"))?;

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

        Ok(Self {
            key_id,
            signing_key,
        })
    }
}

/// Validate the supported Coinbase API key identifier formats.
///
/// Accepted forms:
///
/// - Standalone key identifier.
/// - organizations/{organization}/apiKeys/{key}
///
/// Identifier components are deliberately restricted to a bounded
/// ASCII character set.
pub(super) fn valid_key_id(value: &str) -> bool {
    let component = |part: &str| {
        !part.is_empty()
            && part.len() <= 128
            && part
                .bytes()
                .all(|byte| {
                    byte.is_ascii_alphanumeric()
                        || matches!(byte, b'-' | b'_')
                })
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

/// Decode a Coinbase Ed25519 signing secret.
///
/// Supported representations:
///
/// - Standard Base64 encoding of a 32-byte signing seed.
/// - Standard Base64 encoding of a 64-byte keypair.
///
/// Temporary secret buffers are zeroized when dropped.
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
            .map_err(|_| {
                failure("trading secret must be standard base64")
            })?,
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

            SigningKey::from_keypair_bytes(&pair)
                .map_err(|_| failure("invalid trading key pair"))
        }
        _ => Err(failure(
            "trading secret must decode to 32 or 64 bytes",
        )),
    }
}
