//! Immutable preview evidence.
//!
//! Files bind selected preview fields, a market observation and the
//! prepared order payload and historical instrument units to an intent
//! fingerprint.
//!
//! Checksums detect changes but do not authenticate the evidence author.
//! These files are audit artifacts, not submission authorization.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

use pauli_coinbase::authenticated::OrderPreview;
use pauli_coinbase::book::TopOfBook;
use pauli_core::{OrderKind, Side, TimeInForce};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::intent::{IntentFingerprint, OrderIntent};
use crate::preparation::PreparedOrder;
use crate::{IntentError, failure};

const MAX_BYTES: usize = 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    version: u32,
    sha256: String,
    record: Value,
}

pub fn save_preview_evidence(
    path: impl AsRef<Path>,
    intent: &OrderIntent,
    prepared: &PreparedOrder,
    book: &TopOfBook,
    preview: &OrderPreview,
    local_preflight_passed: bool,
    recorded_at_ms: u64,
) -> Result<(), IntentError> {
    if book.product_id != intent.instrument().destination_symbol() {
        return Err(failure("evidence book does not match intent"));
    }

    if recorded_at_ms < book.received_at_ms {
        return Err(failure("evidence timestamp precedes book receipt"));
    }

    if intent.order().time_in_force() != TimeInForce::GoodTillCancelled {
        return Err(failure("evidence currently supports GTC limit orders"));
    }

    let price = match intent.order().kind() {
        OrderKind::Limit { price } => price,
        OrderKind::Market => {
            return Err(failure("evidence requires a limit"));
        }
    };

    let payload = serde_json::to_value(prepared.payload())
        .map_err(|_| failure("cannot encode prepared payload"))?;

    let expected_payload = json!({
        "client_order_id": intent.order().client_order_id().as_str(),
        "product_id": intent.instrument().destination_symbol(),
        "side": match intent.order().side() {
            Side::Buy => "BUY",
            Side::Sell => "SELL",
        },
        "retail_portfolio_id": intent.identity().portfolio_id(),
        "order_configuration": {
            "limit_limit_gtc": {
                "base_size": intent.instrument()
                    .format_quantity(intent.order().quantity()),
                "limit_price": intent.instrument().format_price(price),
                "post_only": intent.post_only()
            }
        }
    });

    if payload != expected_payload {
        return Err(failure("prepared payload differs from evidence intent"));
    }

    let instrument = intent.instrument();

    let record = json!({
        "instrument": {
            "instrument_id": instrument.id().as_str(),
            "product_id": instrument.destination_symbol(),
            "base_increment": instrument
                .quantity_increment().format_count(1),
            "price_increment": instrument
                .price_increment().format_count(1),
            "minimum_lots": instrument.minimum_quantity().lots(),
            "quantity_lots": intent.order().quantity().lots(),
            "price_ticks": price.ticks()
        },
        "intent_fingerprint": intent.fingerprint().to_string(),
        "proposal_id": intent.identity().proposal_id().as_str(),
        "leg_id": intent.identity().leg_id().as_str(),
        "recorded_at_ms": recorded_at_ms,
        "local_preflight_passed": local_preflight_passed,
        "order_payload": payload,
        "book": book,
        "preview": {
            "preview_id": preview.preview_id,
            "errs": preview.errs,
            "warning": preview.warning,
            "order_total": preview.order_total,
            "commission_total": preview.commission_total
        }
    });

    let envelope = Envelope {
        version: 1,
        sha256: record_hash(&record)?,
        record,
    };

    let bytes = serde_json::to_vec_pretty(&envelope)
        .map_err(|_| failure("cannot encode preview evidence"))?;

    if bytes.len() > MAX_BYTES {
        return Err(failure("preview evidence exceeds size limit"));
    }

    let path = path.as_ref();

    let mut options = OpenOptions::new();
    options.write(true).create_new(true);

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    let mut file = options
        .open(path)
        .map_err(|error| failure(format!("cannot create evidence: {error}")))?;

    file.write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(|error| failure(format!("cannot synchronize evidence: {error}")))?;

    #[cfg(unix)]
    {
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));

        File::open(parent)
            .and_then(|directory| directory.sync_all())
            .map_err(|error| failure(format!("cannot synchronize evidence directory: {error}")))?;
    }

    Ok(())
}

/// Verifies integrity and expected fingerprint.
///
/// The file must remain quiescent during reading. This does not verify
/// live freshness, fee accuracy or authenticated risk approval.
pub fn read_preview_evidence(
    path: impl AsRef<Path>,
    expected: IntentFingerprint,
) -> Result<Value, IntentError> {
    let record = read_verified_record(path.as_ref())?;

    if record["intent_fingerprint"].as_str() != Some(expected.to_string().as_str()) {
        return Err(failure("preview evidence fingerprint mismatch"));
    }

    Ok(record)
}

pub(crate) fn read_verified_record(path: &Path) -> Result<Value, IntentError> {
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|error| failure(format!("cannot inspect evidence: {error}")))?;

    if !metadata.file_type().is_file() {
        return Err(failure("preview evidence must be a regular file"));
    }

    let mut bytes = Vec::new();

    File::open(path)
        .map_err(|error| failure(format!("cannot open evidence: {error}")))?
        .take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| failure(format!("cannot read evidence: {error}")))?;

    if bytes.len() > MAX_BYTES {
        return Err(failure("preview evidence exceeds size limit"));
    }

    let envelope: Envelope =
        serde_json::from_slice(&bytes).map_err(|_| failure("invalid preview evidence schema"))?;

    if envelope.version != 1 {
        return Err(failure("unsupported preview evidence version"));
    }

    if record_hash(&envelope.record)? != envelope.sha256 {
        return Err(failure("preview evidence checksum mismatch"));
    }

    Ok(envelope.record)
}

fn record_hash(record: &Value) -> Result<String, IntentError> {
    let bytes = serde_json::to_vec(record).map_err(|_| failure("cannot encode evidence record"))?;

    Ok(format!("{:x}", Sha256::digest(bytes)))
}
