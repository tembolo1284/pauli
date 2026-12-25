//! Strict typed read of an existing wallet evidence record.

use super::{Result, accounts::Balance, audit::Snapshot, storage};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    source: String,
    portfolio: String,
    client: String,
    product: String,
    cap_cents: u64,
    preview_sha256: String,
    preview_ms: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    binding: Binding,
    phase: String,
    start_ms: u64,
    end_ms: u64,
    usd: Balance,
    btc: Balance,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u8,
    sha256: String,
    body: Body,
}

pub struct Observation {
    raw: Vec<u8>,
    pub snapshot: Snapshot,
    checksum: String,
}

impl Observation {
    pub fn load(path: &Path) -> Result<Self> {
        let raw = storage::bytes(path)?;
        if raw.len() > 1_048_576 {
            return Err("wallet record exceeds size limit".into());
        }
        let record: Record = serde_json::from_slice(&raw)?;
        let body = serde_json::to_value(record.body)?;
        if record.version != 1 || storage::hash(&body)? != record.sha256 {
            return Err("wallet record checksum or version mismatch".into());
        }
        Ok(Self {
            raw,
            snapshot: serde_json::from_value(body)?,
            checksum: record.sha256,
        })
    }

    pub fn unchanged(&self, path: &Path) -> Result<()> {
        if storage::bytes(path)? != self.raw {
            return Err("wallet observation changed during reconstruction".into());
        }
        Ok(())
    }

    pub fn evidence(&self) -> Value {
        json!({
            "file_sha256": storage::sha(&self.raw),
            "body_sha256": self.checksum,
            "body": self.snapshot
        })
    }
}
