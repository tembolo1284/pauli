//! ETH-specific durable diagnostic storage; digest is not authority.
use super::{Capture, err, evaluate};
use crate::{IntentError, failure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

const MAX_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    sha256: String,
    record: Value,
}

fn digest(value: &Value) -> Result<String, IntentError> {
    let bytes = serde_json::to_vec(value).map_err(err)?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

/// Publish only a passing diagnostic. A partial write is inconclusive and
/// must not be overwritten. The caller supplies an unused private path.
pub fn save(path: &Path, capture: &Capture) -> Result<String, IntentError> {
    let record = evaluate(capture)?;
    let sha256 = digest(&record)?;
    let bytes = serde_json::to_vec_pretty(&Envelope {
        sha256: sha256.clone(),
        record,
    })
    .map_err(err)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(failure("diagnostic exceeds evidence size limit"));
    }
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path).map_err(err)?;
    file.write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(err)?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    File::open(parent).and_then(|f| f.sync_all()).map_err(err)?;
    if verify(path)? != sha256 {
        return Err(failure("published diagnostic verification mismatch"));
    }
    Ok(sha256)
}

/// Read-only replay. A content digest is not a signature or proof that the
/// caller obtained observations over an authenticated connection.
pub fn verify(path: &Path) -> Result<String, IntentError> {
    Ok(load_verified(path)?.sha256)
}

/// Integrity-checked observations, not authenticated venue evidence.
pub struct VerifiedDiagnostic {
    sha256: String,
    capture: Capture,
}

impl VerifiedDiagnostic {
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
    pub fn capture(&self) -> &Capture {
        &self.capture
    }
}

pub fn load_verified(path: &Path) -> Result<VerifiedDiagnostic, IntentError> {
    let metadata = std::fs::symlink_metadata(path).map_err(err)?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return Err(failure("expected bounded regular diagnostic file"));
    }
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(err)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(failure("diagnostic exceeds evidence size limit"));
    }
    let envelope: Envelope = serde_json::from_slice(&bytes).map_err(err)?;
    // Requiring the writer's canonical bytes also rejects duplicate keys
    // and edits to the envelope's representation.
    if serde_json::to_vec_pretty(&envelope).map_err(err)? != bytes {
        return Err(failure("noncanonical ETH diagnostic envelope"));
    }
    let capture: Capture = serde_json::from_value(
        envelope
            .record
            .get("capture")
            .ok_or_else(|| failure("missing capture"))?
            .clone(),
    )
    .map_err(err)?;
    if digest(&envelope.record)? != envelope.sha256 || evaluate(&capture)? != envelope.record {
        return Err(failure("diagnostic digest or replay mismatch"));
    }
    Ok(VerifiedDiagnostic {
        sha256: envelope.sha256,
        capture,
    })
}
