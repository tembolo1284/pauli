//! Durable proof of reconciled execution for a saved accepted claim.
//!
//! This is not accounting completion or authority to submit another order.
//! The original claim, terminal checkpoint and optional cancellation records
//! remain required for verification.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::account_lock::PortfolioLease;
use crate::evidence::VenueEvidence;
use crate::monitor::AcceptedClaim;
use crate::settlement::{SettlementAudit, recover_terminal};
use crate::{SubmitError, failure, hash_value, read_json, write_new};

/// The canonical terminal directory is adjacent to the original claim.
pub fn terminal_directory(claim: &AcceptedClaim) -> PathBuf {
    claim.path().with_extension("terminal")
}

pub fn completion_path(claim: &AcceptedClaim) -> PathBuf {
    claim.path().with_extension("completion.json")
}

/// Record verified terminal execution while holding the same portfolio
/// lease used for submission and cancellation. Never overwrite evidence.
pub fn record_completion(
    claim: &AcceptedClaim,
    lock_directory: impl AsRef<Path>,
    completed_at_ms: u64,
) -> Result<SettlementAudit, SubmitError> {
    let _lease = PortfolioLease::acquire(lock_directory, claim.portfolio_id())?;
    let (record, audit) = reconstruct(claim, completed_at_ms)?;
    write_new(&completion_path(claim), &record)?;
    Ok(audit)
}

/// Verify a quiescent completion record and its complete terminal checkpoint.
/// An admission caller must hold the portfolio lease across this check and
/// any later admission decision. This function never grants permission.
pub fn recover_completion(claim: &AcceptedClaim) -> Result<SettlementAudit, SubmitError> {
    let saved = read_json(&completion_path(claim))?;
    let completed_at_ms = timestamp(&saved, "completed_at_ms")?;
    let (expected, audit) = reconstruct(claim, completed_at_ms)?;
    if saved != expected {
        return Err(failure(
            "completion evidence differs from reconstructed record",
        ));
    }
    Ok(audit)
}

fn reconstruct(
    claim: &AcceptedClaim,
    completed_at_ms: u64,
) -> Result<(Value, SettlementAudit), SubmitError> {
    if AcceptedClaim::load(claim.path())? != *claim {
        return Err(failure("accepted claim changed"));
    }
    let instrument = claim
        .historical_instrument()
        .ok_or_else(|| failure("completion requires approved historical instrument metadata"))?;

    let directory = terminal_directory(claim);
    if !fs::symlink_metadata(&directory)
        .map_err(convert)?
        .file_type()
        .is_dir()
    {
        return Err(failure(
            "terminal checkpoint must be a canonical sibling directory",
        ));
    }

    let manifest_path = directory.join("TERMINAL.json");
    let manifest = read_json(&manifest_path)?;
    let audit = recover_terminal(claim, &directory)?;
    let evidence = VenueEvidence::load(claim, directory.join("venue-evidence.json"))?;
    let body = evidence.body()?;

    if read_json(&manifest_path)? != manifest
        || manifest["evidence_sha256"].as_str() != Some(hash_value(&body)?.as_str())
        || !audit.terminal_ready
    {
        return Err(failure("terminal evidence changed or is incomplete"));
    }

    let started_at = timestamp(&body, "started_at_ms")?;
    let finished_at = timestamp(&body, "finished_at_ms")?;
    if completed_at_ms < finished_at {
        return Err(failure("completion precedes the terminal observation"));
    }

    let target = serde_json::to_value(claim).map_err(convert)?;
    let (cancel_intent, cancel_outcome) = cancellation_hashes(claim, &target, started_at)?;

    let record = json!({
        "version": 1,
        "completed_at_ms": completed_at_ms,
        "target": target,
        "instrument": instrument,
        "terminal_sha256": hash_value(&manifest)?,
        "cancel_intent_sha256": cancel_intent,
        "cancel_outcome_sha256": cancel_outcome,
        "audit": audit
    });

    Ok((record, audit))
}

// If cancellation was attempted, the bracketed terminal observation must
// have started strictly after its recorded intent and any recorded outcome.
// A missing outcome is allowed only with later complete terminal evidence;
// the cancellation request is never repeated or inferred from this record.
fn cancellation_hashes(
    claim: &AcceptedClaim,
    target: &Value,
    observed_from: u64,
) -> Result<(Option<String>, Option<String>), SubmitError> {
    let intent = optional_record(&claim.path().with_extension("cancel-intent.json"))?;
    let outcome = optional_record(&claim.path().with_extension("cancel-outcome.json"))?;

    let Some(intent) = intent else {
        if outcome.is_some() {
            return Err(failure("cancellation outcome lacks its intent"));
        }
        return Ok((None, None));
    };

    let intent_at = timestamp(&intent, "intent_at_ms")?;
    let approved_at = timestamp(&intent, "approved_at_ms")?;
    let lookup_at = timestamp(&intent, "lookup_started_at_ms")?;
    if intent["version"].as_u64() != Some(1)
        || intent["target"] != *target
        || intent["confirmation"].as_str() != Some(claim.confirmation_text().as_str())
        || intent["request"] != json!({"order_ids": [claim.venue_order_id()]})
        || approved_at > lookup_at
        || lookup_at < claim.accepted_at_ms()
        || intent_at < lookup_at
        || observed_from <= intent_at
    {
        return Err(failure(
            "invalid cancellation intent or stale terminal observation",
        ));
    }

    let intent_hash = hash_value(&intent)?;
    let outcome_hash = if let Some(outcome) = outcome {
        let recorded = timestamp(&outcome, "recorded_at_ms")?;
        if outcome["version"].as_u64() != Some(1)
            || outcome["target"] != *target
            || outcome["intent_sha256"].as_str() != Some(intent_hash.as_str())
            || recorded < intent_at
            || observed_from <= recorded
            || outcome.get("outcome").is_none()
        {
            return Err(failure(
                "invalid cancellation outcome or stale terminal observation",
            ));
        }
        Some(hash_value(&outcome)?)
    } else {
        None
    };

    Ok((Some(intent_hash), outcome_hash))
}

fn optional_record(path: &Path) -> Result<Option<Value>, SubmitError> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() => read_json(path).map(Some),
        Ok(_) => Err(failure("cancellation evidence is not a regular file")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(convert(error)),
    }
}

fn timestamp(value: &Value, field: &str) -> Result<u64, SubmitError> {
    value[field]
        .as_u64()
        .ok_or_else(|| failure(format!("missing {field}")))
}

fn convert(error: impl std::fmt::Display) -> SubmitError {
    failure(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::approval::ApprovedPlan;
    use crate::guard::claim_once;
    use crate::plan::{PlanDraft, PlanMode};
    use crate::settlement::{SettlementUnits, audit, publish_terminal};
    use pauli_coinbase::submission::{AcceptedOrder, SubmissionOutcome};
    use pauli_core::{ClientOrderId, Side};
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            loop {
                let path = std::env::temp_dir().join(format!(
                    "pauli-completion-{}-{}",
                    std::process::id(),
                    NEXT_ID.fetch_add(1, Ordering::Relaxed)
                ));
                match fs::create_dir(&path) {
                    Ok(()) => return Self(path),
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(error) => panic!("cannot create scratch directory: {error}"),
                }
            }
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn accepted(directory: &Path) -> AcceptedClaim {
        let record: Value =
            serde_json::from_str(include_str!("../fixtures/preview-record.json")).unwrap();
        let path = directory.join("preview.json");
        write_new(
            &path,
            &json!({
                "version": 1,
                "sha256": hash_value(&record).unwrap(),
                "record": record
            }),
        )
        .unwrap();

        let plan =
            PlanDraft::from_preview_evidence(path, PlanMode::OfflineOnly, 2_000, 10_000, 5_000)
                .unwrap();
        let confirmation = plan.confirmation_text();
        let approved = ApprovedPlan::approve(plan, "test-operator", &confirmation, 2_100).unwrap();
        let permit = claim_once(directory, approved, 2_200).unwrap();
        let path = permit.attempt_path().to_owned();
        permit.mark_send_started(2_300).unwrap();
        permit
            .record_outcome(
                SubmissionOutcome::Accepted(AcceptedOrder {
                    venue_order_id: "venue-order-1".to_owned(),
                    client_order_id: ClientOrderId::new("demo-client-1").unwrap(),
                    product_id: "BTC-USD".to_owned(),
                    side: Side::Buy,
                }),
                2_400,
            )
            .unwrap();
        AcceptedClaim::load(path).unwrap()
    }

    fn evidence(claim: &AcceptedClaim) -> VenueEvidence {
        let raw: Value =
            serde_json::from_str(include_str!("../fixtures/terminal-evidence.json")).unwrap();
        VenueEvidence::offline(
            claim,
            100_000,
            100_100,
            raw["order"].clone(),
            raw["pages"].as_array().unwrap().clone(),
            raw["order"].clone(),
        )
        .unwrap()
    }

    fn terminal(claim: &AcceptedClaim) {
        publish_terminal(
            claim,
            &evidence(claim),
            &SettlementUnits::from_claim(claim).unwrap(),
            terminal_directory(claim),
        )
        .unwrap();
    }

    #[test]
    fn completion_round_trip_and_checkpoint_damage() {
        let scratch = Scratch::new();
        let claim = accepted(&scratch.0);
        assert!(record_completion(&claim, &scratch.0, 100_200).is_err());
        terminal(&claim);
        assert!(record_completion(&claim, &scratch.0, 100_000).is_err());
        let report = record_completion(&claim, &scratch.0, 100_200).unwrap();
        assert_eq!(report.recovered_filled_lots, 1_000_000);
        assert_eq!(recover_completion(&claim).unwrap(), report);
        assert!(record_completion(&claim, &scratch.0, 100_300).is_err());
        assert!(claim.path().exists());
        fs::write(
            terminal_directory(&claim).join("checkpoint/journal.bin"),
            b"damaged",
        )
        .unwrap();
        assert!(recover_completion(&claim).is_err());
    }

    #[test]
    fn completion_cannot_ignore_cancellation_evidence() {
        let scratch = Scratch::new();
        let claim = accepted(&scratch.0);
        terminal(&claim);
        write_new(
            &claim.path().with_extension("cancel-outcome.json"),
            &json!({}),
        )
        .unwrap();
        assert!(record_completion(&claim, &scratch.0, 100_200).is_err());
        assert!(!completion_path(&claim).exists());
    }

    #[test]
    fn completion_preserves_original_lot_units() {
        let scratch = Scratch::new();
        let claim = accepted(&scratch.0);
        let evidence = evidence(&claim);
        let mut units = SettlementUnits::from_claim(&claim).unwrap();

        // The payload and fills would still align, but the lot count
        // would differ from the approved execution.
        units.base_increment = "0.00000002".to_owned();
        assert!(audit(&claim, &evidence, &units).is_err());

        units.base_increment = "0.000000010".to_owned();
        let report = audit(&claim, &evidence, &units).unwrap();
        assert_eq!(report.recovered_filled_lots, 1_000_000);
        assert!(report.terminal_ready);
    }
}
