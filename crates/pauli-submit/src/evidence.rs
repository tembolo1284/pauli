//! Immutable order-bracketed fill observations. No trading authorization.
//!
//! A complete pagination scan is not an atomic venue snapshot.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use pauli_coinbase::history::HistoricalFill;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::monitor::{AcceptedClaim, assess_order};
#[cfg(feature = "live-trading")]
use crate::plan::PlanMode;
use crate::{SubmitError, failure, hash_value, read_json, write_new};

const MAX_PAGES: usize = 100;
const MAX_FILLS: usize = 10_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VenueEvidence {
    target: Value,
    started_at_ms: u64,
    finished_at_ms: u64,
    before: Value,
    pages: Vec<Value>,
    after: Value,
}

impl VenueEvidence {
    /// Constructs explicitly offline evidence from fictional responses.
    pub fn offline(
        claim: &AcceptedClaim,
        started_at_ms: u64,
        finished_at_ms: u64,
        before: Value,
        pages: Vec<Value>,
        after: Value,
    ) -> Result<Self, SubmitError> {
        if claim.mode() != crate::plan::PlanMode::OfflineOnly {
            return Err(failure("offline evidence requires an OfflineOnly claim"));
        }
        Self::new(claim, started_at_ms, finished_at_ms, before, pages, after)
    }

    fn new(
        claim: &AcceptedClaim,
        started_at_ms: u64,
        finished_at_ms: u64,
        before: Value,
        pages: Vec<Value>,
        after: Value,
    ) -> Result<Self, SubmitError> {
        let evidence = Self {
            target: serde_json::to_value(claim).map_err(convert)?,
            started_at_ms,
            finished_at_ms,
            before,
            pages,
            after,
        };
        evidence.validate(claim)?;
        Ok(evidence)
    }

    pub fn before(&self) -> &Value {
        &self.before
    }

    pub fn after(&self) -> &Value {
        &self.after
    }

    pub fn validate(&self, claim: &AcceptedClaim) -> Result<(), SubmitError> {
        if self.target != serde_json::to_value(claim).map_err(convert)?
            || self.started_at_ms < claim.accepted_at_ms()
            || self.finished_at_ms < self.started_at_ms
        {
            return Err(failure("evidence identity or timestamps mismatch"));
        }

        for observation in [&self.before, &self.after] {
            assess_order(claim, claim.portfolio_id(), observation)?;
        }
        self.unique_fills(claim)?;
        Ok(())
    }

    /// Validate page boundaries, identity and duplicate execution reports.
    /// Full original fill objects are retained, including fee fields.
    pub fn unique_fills(&self, claim: &AcceptedClaim) -> Result<Vec<Value>, SubmitError> {
        if self.pages.is_empty() || self.pages.len() > MAX_PAGES {
            return Err(failure("invalid fill page count"));
        }

        let mut cursors = BTreeSet::new();
        let mut unique = BTreeMap::<String, Value>::new();
        let mut count = 0;

        for (index, page) in self.pages.iter().enumerate() {
            let (fills, cursor) = page_parts(page)?;
            let final_page = index + 1 == self.pages.len();
            if final_page != cursor.is_none() {
                return Err(failure("incomplete or inconsistent fill pagination"));
            }
            if let Some(cursor) = cursor {
                if !cursors.insert(cursor) {
                    return Err(failure("repeated fill cursor"));
                }
            }

            count += fills.len();
            if count > MAX_FILLS {
                return Err(failure("fill evidence exceeds record limit"));
            }

            for raw in fills {
                let fill: HistoricalFill = serde_json::from_value(raw.clone()).map_err(convert)?;
                if fill.order_id != claim.venue_order_id()
                    || fill.product_id != claim.product_id()
                    || fill.side != "BUY"
                    || fill.size_in_quote
                    || fill.entry_id.is_empty()
                    || fill.trade_id.is_empty()
                    || fill.trade_time.is_empty()
                    || raw["retail_portfolio_id"].as_str() != Some(claim.portfolio_id())
                    || raw["trade_type"].as_str() != Some("FILL")
                {
                    return Err(failure("fill identity, portfolio, type or units mismatch"));
                }

                if let Some(previous) = unique.get(&fill.entry_id) {
                    if previous != raw {
                        return Err(failure("conflicting duplicate fill reports"));
                    }
                } else {
                    unique.insert(fill.entry_id, raw.clone());
                }
            }
        }

        Ok(unique.into_values().collect())
    }

    pub(crate) fn body(&self) -> Result<Value, SubmitError> {
        serde_json::to_value(self).map_err(convert)
    }

    pub fn save_new(
        &self,
        claim: &AcceptedClaim,
        path: impl AsRef<Path>,
    ) -> Result<(), SubmitError> {
        self.validate(claim)?;
        let body = self.body()?;
        write_new(
            path.as_ref(),
            &json!({
                "version": 1,
                "sha256": hash_value(&body)?,
                "evidence": body
            }),
        )
    }

    pub fn load(claim: &AcceptedClaim, path: impl AsRef<Path>) -> Result<Self, SubmitError> {
        let envelope = read_json(path.as_ref())?;
        let body = &envelope["evidence"];
        if envelope["version"].as_u64() != Some(1)
            || envelope["sha256"].as_str() != Some(hash_value(body)?.as_str())
        {
            return Err(failure("venue evidence checksum or version mismatch"));
        }
        let evidence: Self = serde_json::from_value(body.clone()).map_err(convert)?;
        evidence.validate(claim)?;
        Ok(evidence)
    }
}

fn page_parts(page: &Value) -> Result<(&Vec<Value>, Option<&str>), SubmitError> {
    if page
        .get("proof_token_required")
        .is_some_and(|value| value.as_bool() != Some(false))
    {
        return Err(failure("additional fill authentication required"));
    }

    let fills = page["fills"]
        .as_array()
        .ok_or_else(|| failure("missing fill array"))?;

    if fills.len() > MAX_FILLS {
        return Err(failure("fill page exceeds record limit"));
    }

    let cursor = match page.get("cursor") {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) if value.is_empty() => None,
        Some(Value::String(value)) if value.len() <= 4096 => Some(value.as_str()),
        _ => return Err(failure("invalid fill cursor")),
    };

    Ok((fills, cursor))
}

/// Read-only collection using a single View-only authenticated session.
/// Order observations bracket the entire targeted pagination scan.
#[cfg(feature = "live-trading")]
pub fn capture_live(
    claim: &AcceptedClaim,
    env_file: impl AsRef<Path>,
) -> Result<VenueEvidence, SubmitError> {
    use crate::now_millis;
    use crate::trading::TradingSession;

    if claim.mode() != PlanMode::SupervisedLive {
        return Err(failure("OfflineOnly claim cannot reach Coinbase"));
    }

    let session = TradingSession::readonly_from_env_file(env_file.as_ref())?;
    let info = session.permissions()?;

    if info.portfolio_uuid != claim.portfolio_id() {
        return Err(failure("read-only portfolio differs from claim"));
    }

    let started = now_millis()?;
    let before = session.lookup_order(claim.venue_order_id())?;

    assess_order(claim, &info.portfolio_uuid, &before)?;

    let pages = collect_pages(claim.venue_order_id(), |query| {
        session.get("/api/v3/brokerage/orders/historical/fills", query)
    })?;

    let after = session.lookup_order(claim.venue_order_id())?;

    if session.permissions()?.portfolio_uuid != claim.portfolio_id() {
        return Err(failure("read-only portfolio changed"));
    }

    VenueEvidence::new(claim, started, now_millis()?, before, pages, after)
}

#[cfg(any(feature = "live-trading", test))]
fn collect_pages(
    venue_order_id: &str,
    mut fetch: impl FnMut(&[(&'static str, String)]) -> Result<Value, SubmitError>,
) -> Result<Vec<Value>, SubmitError> {
    let mut pages = Vec::new();
    let mut seen = BTreeSet::new();
    let mut cursor = None::<String>;
    let mut count = 0;
    let mut bytes = 0;

    for page_number in 1..=MAX_PAGES {
        // Use Coinbase's default page size. unique_fills checks the product
        // and portfolio of every fill against the original claim.
        let mut query = vec![("order_ids", venue_order_id.to_owned())];
        if let Some(value) = cursor {
            query.push(("cursor", value));
        }
        let page = fetch(&query)
            .map_err(|error| failure(format!("{error} (order_ids page {page_number})")))?;

        bytes += serde_json::to_vec(&page).map_err(convert)?.len();

        if bytes > crate::MAX_FILE_BYTES {
            return Err(failure("fill pages exceed capture byte limit"));
        }

        let (fills, next) = page_parts(&page)?;

        count += fills.len();

        if count > MAX_FILLS {
            return Err(failure("fill history record limit exceeded"));
        }

        cursor = next.map(str::to_owned);
        pages.push(page);

        match &cursor {
            None => return Ok(pages),
            Some(value) if seen.insert(value.clone()) => (),
            _ => return Err(failure("repeated fill cursor")),
        }
    }

    Err(failure("fill history page limit exceeded"))
}

fn convert(error: impl std::fmt::Display) -> SubmitError {
    failure(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_uses_only_the_venue_order_id_and_optional_cursor() {
        let mut requests = Vec::new();
        let pages = collect_pages("venue-1", |query| {
            requests.push(query.to_vec());
            let next = match requests.len() {
                1 => "opaque+/=",
                2 => "next",
                _ => "",
            };
            Ok(json!({"fills": [], "cursor": next}))
        })
        .unwrap();

        let id = ("order_ids", "venue-1".to_owned());
        assert_eq!(pages.len(), 3);
        assert_eq!(requests[0].as_slice(), std::slice::from_ref(&id));
        assert_eq!(
            requests[1],
            [id.clone(), ("cursor", "opaque+/=".to_owned())]
        );
        assert_eq!(requests[2], [id, ("cursor", "next".to_owned())]);
    }

    #[test]
    fn failed_page_stops_without_retry_or_partial_results() {
        let mut calls = 0;
        let error = collect_pages("venue-1", |_| {
            calls += 1;
            if calls == 1 {
                Ok(json!({"fills": [], "cursor": "private-cursor"}))
            } else {
                Err(failure("HTTP 400"))
            }
        })
        .unwrap_err();
        assert_eq!(calls, 2);
        assert_eq!(error.to_string(), "HTTP 400 (order_ids page 2)");
    }

    #[test]
    fn cursor_cycles_are_rejected() {
        assert!(collect_pages("venue-1", |_| Ok(json!({"fills": [], "cursor": "cycle"}))).is_err());
    }

    #[test]
    fn proof_token_blocks_collection() {
        assert!(
            collect_pages("venue-1", |_| Ok(
                json!({"fills": [], "proof_token_required": true})
            ))
            .is_err()
        );
    }
}
