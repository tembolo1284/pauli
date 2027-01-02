//! Supervised execution planning and submission.
//!
//! Live transmission is compiled only with the live-trading feature.
//! Read-only, simulator and pilot review workflows remain available.

pub mod account_lock;
pub mod admission;
pub mod approval;
pub mod btc_market;
pub mod cancel;
pub mod completion;
pub mod evidence;
pub mod execution;
pub mod final_checks;
pub mod guard;
pub mod inspection;
pub mod market_drill;
pub mod monitor;
pub mod pilot;
pub mod plan;
pub mod resolution;
pub mod settlement;
pub mod transport;
pub mod venue;

#[cfg(feature = "live-trading")]
pub mod live;

#[cfg(feature = "live-trading")]
mod trading;

mod publication;

pub(crate) use publication::write_new;

use std::error::Error;
use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;
use sha2::{Digest, Sha256};

const MAX_FILE_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmitError(String);

impl fmt::Display for SubmitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for SubmitError {}

pub fn now_millis() -> Result<u64, SubmitError> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| failure("system clock is before Unix epoch"))?;

    u64::try_from(elapsed.as_millis()).map_err(|_| failure("timestamp exceeds supported range"))
}

pub(crate) fn failure(message: impl Into<String>) -> SubmitError {
    SubmitError(message.into())
}

pub(crate) fn hash_value(value: &Value) -> Result<String, SubmitError> {
    let bytes =
        serde_json::to_vec(value).map_err(|_| failure("cannot encode value for hashing"))?;

    Ok(format!("{:x}", Sha256::digest(bytes)))
}

pub(crate) fn read_json(path: &Path) -> Result<Value, SubmitError> {
    let mut bytes = Vec::new();

    File::open(path)
        .map_err(|error| failure(format!("cannot open file: {error}")))?
        .take((MAX_FILE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| failure(format!("cannot read file: {error}")))?;

    if bytes.len() > MAX_FILE_BYTES {
        return Err(failure("file exceeds size limit"));
    }

    serde_json::from_slice(&bytes).map_err(|_| failure("invalid JSON file"))
}
