//! Immutable supervised order plans derived from preview evidence.
//!
//! Preview evidence is locally trusted input. Its checksum detects
//! modification, not an attacker who can rewrite the evidence.
//!
//! This initial pilot policy supports post-only USD spot buys with
//! limit-price notional between $1 and $25.

use std::cmp::Ordering;
use std::path::Path;

use pauli_coinbase::authenticated::{OrderPreview, PreviewRequest};
use pauli_coinbase::book::TopOfBook;
use pauli_core::ClientOrderId;
use pauli_intent::decimal::ExactDecimal;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{SubmitError, failure, hash_value, read_json};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlanMode {
    OfflineOnly,
    SupervisedLive,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanDraft {
    version: u32,
    mode: PlanMode,
    evidence_record: Value,
    evidence_sha256: String,
    created_at_ms: u64,
    expires_at_ms: u64,
    max_evidence_age_ms: u64,
    digest: String,
}

impl PlanDraft {
    pub fn from_preview_evidence(
        path: impl AsRef<Path>,
        mode: PlanMode,
        now_ms: u64,
        max_evidence_age_ms: u64,
        lifetime_ms: u64,
    ) -> Result<Self, SubmitError> {
        if max_evidence_age_ms == 0 || max_evidence_age_ms > 60_000 {
            return Err(failure("evidence age limit must be 1 to 60000 ms"));
        }

        if lifetime_ms == 0 || lifetime_ms > 30_000 {
            return Err(failure("plan lifetime must be 1 to 30000 ms"));
        }

        let envelope = read_json(path.as_ref())?;

        if envelope["version"].as_u64() != Some(1) {
            return Err(failure("unsupported preview evidence version"));
        }

        let record = envelope
            .get("record")
            .cloned()
            .ok_or_else(|| failure("preview evidence lacks a record"))?;

        let evidence_sha256 = hash_value(&record)?;

        if envelope["sha256"].as_str() != Some(evidence_sha256.as_str()) {
            return Err(failure("preview evidence checksum mismatch"));
        }

        let recorded_at_ms = validate_evidence(&record, now_ms, max_evidence_age_ms)?;

        let evidence_deadline = recorded_at_ms
            .checked_add(max_evidence_age_ms)
            .ok_or_else(|| failure("evidence deadline overflow"))?;

        let expires_at_ms = now_ms
            .checked_add(lifetime_ms)
            .ok_or_else(|| failure("plan deadline overflow"))?
            .min(evidence_deadline);

        if expires_at_ms <= now_ms {
            return Err(failure("preview evidence has no remaining lifetime"));
        }

        let mut plan = Self {
            version: 1,
            mode,
            evidence_record: record,
            evidence_sha256,
            created_at_ms: now_ms,
            expires_at_ms,
            max_evidence_age_ms,
            digest: String::new(),
        };

        plan.digest = hash_value(&plan.unsigned())?;
        Ok(plan)
    }

    pub fn validate(&self, now_ms: u64) -> Result<(), SubmitError> {
        if self.version != 1 || self.max_evidence_age_ms == 0 || self.max_evidence_age_ms > 60_000 {
            return Err(failure("unsupported plan configuration"));
        }

        if hash_value(&self.unsigned())? != self.digest {
            return Err(failure("plan digest mismatch"));
        }

        if hash_value(&self.evidence_record)? != self.evidence_sha256 {
            return Err(failure("plan evidence checksum mismatch"));
        }

        let recorded_at = validate_evidence(
            &self.evidence_record,
            self.created_at_ms,
            self.max_evidence_age_ms,
        )?;

        let max_expiry = self
            .created_at_ms
            .checked_add(30_000)
            .ok_or_else(|| failure("plan lifetime overflow"))?
            .min(
                recorded_at
                    .checked_add(self.max_evidence_age_ms)
                    .ok_or_else(|| failure("evidence lifetime overflow"))?,
            );

        if self.expires_at_ms <= self.created_at_ms || self.expires_at_ms > max_expiry {
            return Err(failure("invalid plan expiry"));
        }

        if now_ms < self.created_at_ms || now_ms >= self.expires_at_ms {
            return Err(failure("plan is not currently valid"));
        }

        Ok(())
    }

    pub fn mode(&self) -> PlanMode {
        self.mode
    }

    pub fn digest(&self) -> &str {
        &self.digest
    }

    pub fn expires_at_ms(&self) -> u64 {
        self.expires_at_ms
    }

    pub fn payload(&self) -> &Value {
        &self.evidence_record["order_payload"]
    }

    pub fn portfolio_id(&self) -> &str {
        self.payload()["retail_portfolio_id"]
            .as_str()
            .expect("validated portfolio")
    }

    pub fn client_order_id(&self) -> &str {
        self.payload()["client_order_id"]
            .as_str()
            .expect("validated client order ID")
    }

    pub fn product_id(&self) -> &str {
        self.payload()["product_id"]
            .as_str()
            .expect("validated product")
    }

    pub fn confirmation_text(&self) -> String {
        format!("APPROVE ONE ORDER {}", self.digest)
    }

    fn unsigned(&self) -> Value {
        json!({
            "version": self.version,
            "mode": self.mode,
            "destination": "coinbase-spot",
            "evidence_record": self.evidence_record,
            "evidence_sha256": self.evidence_sha256,
            "created_at_ms": self.created_at_ms,
            "expires_at_ms": self.expires_at_ms,
            "max_evidence_age_ms": self.max_evidence_age_ms
        })
    }
}

fn validate_evidence(record: &Value, now_ms: u64, max_age_ms: u64) -> Result<u64, SubmitError> {
    if record["local_preflight_passed"].as_bool() != Some(true) {
        return Err(failure("local preflight did not pass"));
    }

    let fingerprint = record["intent_fingerprint"]
        .as_str()
        .ok_or_else(|| failure("missing intent fingerprint"))?;

    if fingerprint.len() != 64
        || !fingerprint
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    {
        return Err(failure("invalid intent fingerprint"));
    }

    let recorded_at_ms = record["recorded_at_ms"]
        .as_u64()
        .ok_or_else(|| failure("missing preview observation time"))?;

    let age = now_ms
        .checked_sub(recorded_at_ms)
        .ok_or_else(|| failure("preview evidence is from the future"))?;

    if age >= max_age_ms {
        return Err(failure("preview evidence is stale"));
    }

    let payload = record
        .get("order_payload")
        .ok_or_else(|| failure("missing order payload"))?;

    PreviewRequest::from_order_payload(payload.clone())
        .map_err(|error| failure(error.to_string()))?;

    if payload["side"].as_str() != Some("BUY") {
        return Err(failure("first supervised policy supports buys only"));
    }

    if !matches!(
        payload["product_id"].as_str(),
        Some("BTC-USD" | "ETH-USD" | "SOL-USD")
    ) {
        return Err(failure("product is outside the supervised pilot policy"));
    }

    let limit = &payload["order_configuration"]["limit_limit_gtc"];

    if limit["post_only"].as_bool() != Some(true) {
        return Err(failure("pilot plan requires post-only behavior"));
    }

    let quantity = decimal_field(limit, "base_size")?;
    let price = decimal_field(limit, "limit_price")?;
    let notional = quantity
        .checked_mul(price)
        .map_err(|error| failure(error.to_string()))?;

    let minimum = ExactDecimal::parse("1").map_err(decimal_error)?;
    let maximum = ExactDecimal::parse("25").map_err(decimal_error)?;

    if notional.compare(minimum).map_err(decimal_error)? == Ordering::Less
        || notional.compare(maximum).map_err(decimal_error)? == Ordering::Greater
    {
        return Err(failure("pilot notional must be between $1 and $25"));
    }

    let preview: OrderPreview = serde_json::from_value(record["preview"].clone())
        .map_err(|_| failure("invalid preview response evidence"))?;

    if !preview.has_clean_preview() {
        return Err(failure("venue preview has errors, warnings or no ID"));
    }

    for value in [
        preview.order_total.as_deref(),
        preview.commission_total.as_deref(),
    ] {
        ExactDecimal::parse(
            value
                .filter(|value| !value.is_empty())
                .ok_or_else(|| failure("preview estimate is unavailable"))?,
        )
        .map_err(decimal_error)?;
    }

    let book: TopOfBook = serde_json::from_value(record["book"].clone())
        .map_err(|_| failure("invalid retained book"))?;

    if book.product_id != payload["product_id"].as_str().unwrap_or("")
        || book.requested_at_ms > book.received_at_ms
        || book.received_at_ms > recorded_at_ms
    {
        return Err(failure("book identity or timestamps are inconsistent"));
    }

    if recorded_at_ms - book.received_at_ms > max_age_ms {
        return Err(failure("retained book receipt is stale"));
    }

    if book.venue_time_ms > recorded_at_ms {
        if book.venue_time_ms - recorded_at_ms > 2_000 {
            return Err(failure("book timestamp exceeds clock tolerance"));
        }
    } else if recorded_at_ms - book.venue_time_ms > max_age_ms {
        return Err(failure("retained destination book is stale"));
    }

    let bid = ExactDecimal::parse(&book.bid_price).map_err(decimal_error)?;
    let ask = ExactDecimal::parse(&book.ask_price).map_err(decimal_error)?;

    if bid.is_zero()
        || bid.compare(ask).map_err(decimal_error)? != Ordering::Less
        || price.compare(bid).map_err(decimal_error)? == Ordering::Greater
    {
        return Err(failure(
            "pilot buy price is inconsistent with passive policy",
        ));
    }

    ClientOrderId::new(
        payload["client_order_id"]
            .as_str()
            .ok_or_else(|| failure("missing client order ID"))?,
    )
    .map_err(|error| failure(error.to_string()))?;

    Ok(recorded_at_ms)
}

fn decimal_field(value: &Value, name: &str) -> Result<ExactDecimal, SubmitError> {
    ExactDecimal::parse(
        value[name]
            .as_str()
            .ok_or_else(|| failure(format!("missing decimal field {name}")))?,
    )
    .map_err(decimal_error)
}

fn decimal_error(error: impl std::fmt::Display) -> SubmitError {
    failure(error.to_string())
}
