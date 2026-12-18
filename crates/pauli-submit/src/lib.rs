//! Supervised execution planning and submission.
//!
//! Live transmission is compiled only with the live-trading feature.
//! The read-only and simulator workflows remain available by default.

pub mod account_lock;
pub mod admission;
pub mod approval;
pub mod cancel;
pub mod completion;
pub mod evidence;
pub mod execution;
pub mod final_checks;
pub mod guard;
pub mod inspection;
pub mod monitor;
pub mod plan;
pub mod settlement;
pub mod transport;

#[cfg(feature = "live-trading")]
pub mod live;

#[cfg(feature = "live-trading")]
mod trading;

use std::error::Error;
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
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

    u64::try_from(elapsed.as_millis())
        .map_err(|_| failure("timestamp exceeds supported range"))
}

pub(crate) fn failure(
    message: impl Into<String>,
) -> SubmitError {
    SubmitError(message.into())
}

pub(crate) fn hash_value(
    value: &Value,
) -> Result<String, SubmitError> {
    let bytes = serde_json::to_vec(value)
        .map_err(|_| failure("cannot encode value for hashing"))?;

    Ok(format!("{:x}", Sha256::digest(bytes)))
}

pub(crate) fn read_json(
    path: &Path,
) -> Result<Value, SubmitError> {
    let mut bytes = Vec::new();

    File::open(path)
        .map_err(|error| {
            failure(format!("cannot open file: {error}"))
        })?
        .take((MAX_FILE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| {
            failure(format!("cannot read file: {error}"))
        })?;

    if bytes.len() > MAX_FILE_BYTES {
        return Err(failure("file exceeds size limit"));
    }

    serde_json::from_slice(&bytes)
        .map_err(|_| failure("invalid JSON file"))
}

pub(crate) fn write_new(
    path: &Path,
    value: &Value,
) -> Result<(), SubmitError> {
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|_| failure("cannot encode output file"))?;

    if bytes.len() > MAX_FILE_BYTES {
        return Err(failure("output file exceeds size limit"));
    }

    let mut options = OpenOptions::new();

    options.write(true).create_new(true);

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    let mut file = options.open(path).map_err(|error| {
        failure(format!("cannot create output file: {error}"))
    })?;

    file.write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(|error| {
            failure(format!("cannot synchronize output: {error}"))
        })?;

    #[cfg(unix)]
    {
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));

        File::open(parent)
            .and_then(|directory| directory.sync_all())
            .map_err(|error| {
                failure(format!(
                    "cannot synchronize output directory: {error}"
                ))
            })?;
    }

    Ok(())
}
