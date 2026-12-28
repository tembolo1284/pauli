//! Offline-only spot sell execution evidence and exact-prefix journal recovery.
//! A missing report is never regenerated after a send marker.
mod model;

use super::{FreshSellEvidence, Result, SellProposal, consume, inspect};
use pauli_core::journal::JournalWriter;
use pauli_core::lifecycle::OrderStatus;
use pauli_core::replay::{ReplayRecord, replay};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_crypto::{Policy, Snapshot};
use riskrt_pauli::durable::DurableReviewer;
use serde_json::{Value, json};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::num::NonZeroUsize;
use std::path::Path;

const MAX_RECORDS: usize = 8;
const MAX_JSON: u64 = 1_048_576;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scenario {
    Full,
    Partial,
    Zero,
}
impl Scenario {
    fn name(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Partial => "partial",
            Self::Zero => "zero",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopAfter {
    Complete,
    Consumed,
    Marker,
    Report,
}

/// One synthetic order directory, under an exclusively owned fixture root.
pub struct FixtureExecution<'a> {
    pub directory: &'a Path,
    pub proposal: &'a SellProposal,
    pub scenario: Scenario,
}

pub struct FixtureAdmission<'a> {
    pub policy: &'a Policy,
    pub risk_snapshot: &'a Snapshot,
    pub fresh: FreshSellEvidence<'a>,
}

fn sync_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn publish(path: &Path, value: &Value) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value)?;
    if bytes.len() as u64 > MAX_JSON {
        return Err("fixture evidence too large".into());
    }
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    sync_dir(path.parent().ok_or("missing evidence parent")?)
}

fn load(path: &Path) -> Result<Value> {
    if !fs::symlink_metadata(path)?.file_type().is_file() {
        return Err("expected regular fixture evidence file".into());
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_JSON + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_JSON {
        return Err("fixture evidence too large".into());
    }
    Ok(serde_json::from_slice(&bytes)?)
}

fn sync_evidence(path: &Path) -> Result<()> {
    File::open(path)?.sync_all()?;
    sync_dir(path.parent().ok_or("missing evidence parent")?)
}

impl FixtureExecution<'_> {
    fn claim(&self, risk: &Value, review: Option<&Value>) -> Value {
        let mut claim = json!({
            "schema": "pauli.fixture-sell-claim.v1",
            "mode": "OfflineOnly", "scenario": self.scenario.name(),
            "binding_id": self.proposal.binding_id(),
            "intent_fingerprint": self.proposal.fingerprint(),
            "approval_id": risk["approval_id"], "client_order_id": risk["client_order_id"],
            "plan": self.proposal.plan(), "trading_authorized": false,
        });
        if let Some(review) = review {
            claim["preview_admission"] = review.clone();
        }
        claim
    }

    fn report(&self, risk: &Value, modeled: &Value, review: Option<&Value>) -> Value {
        json!({
            "schema": "pauli.fixture-sell-report.v1",
            "claim": self.claim(risk, review), "consumed_risk_receipt": risk,
            "settlement": modeled, "synthetic_attempts": 1,
            "submission_requests": 0, "ledger_postings": 0, "reservation_releases": 0,
        })
    }

    /// Claim -> register -> consume -> send marker -> retained simulated report.
    /// No live transport, order payload, retry, posting or release is callable.
    pub fn execute(
        &self,
        reviewer: &mut DurableReviewer,
        lease: &PortfolioLease,
        admission: FixtureAdmission<'_>,
        stop: StopAfter,
    ) -> Result<Value> {
        self.execute_inner(reviewer, lease, admission, stop, None)
    }

    pub(super) fn execute_inner(
        &self,
        reviewer: &mut DurableReviewer,
        lease: &PortfolioLease,
        admission: FixtureAdmission<'_>,
        stop: StopAfter,
        review: Option<&Value>,
    ) -> Result<Value> {
        self.check_review(review)?;
        let risk = inspect(self.proposal, reviewer, lease)?;
        if risk["risk_state"] != "Reserved" {
            return Err("fixture execution requires a new reserved approval".into());
        }
        let (modeled, records) = model::model(self.proposal, self.scenario)?;
        // Validate the complete hypothetical lifecycle before any mutation.
        replay(NonZeroUsize::MIN, &records)?;
        fs::create_dir(self.directory)?;
        sync_dir(self.directory.parent().ok_or("missing fixture parent")?)?;
        publish(
            &self.directory.join("claim.json"),
            &self.claim(&risk, review),
        )?;
        let mut writer = JournalWriter::create(self.directory.join("journal.bin"))?;
        writer.append(&records[0])?;
        let consumed = consume(
            self.proposal,
            reviewer,
            lease,
            admission.policy,
            admission.risk_snapshot,
            admission.fresh,
        )?;
        if stop == StopAfter::Consumed {
            return Err("fixture interruption after consumption; no send marker".into());
        }
        writer.append(&records[1])?;
        if stop == StopAfter::Marker {
            return Err("fixture interruption after send marker; no retained report".into());
        }

        // The sole simulated response publication is after durable send-start.
        // The pure model itself has no side effects or transport.
        publish(
            &self.directory.join("report.json"),
            &self.report(&consumed, &modeled, review),
        )?;
        writer.append(&records[2])?;
        if stop == StopAfter::Report {
            // Retain a partial journal; a passive remainder can be pending
            // cancellation, but never reports terminal completion yet.
            for record in &records[3..] {
                use pauli_core::{lifecycle::OrderEvent, replay::RecordAction};
                match record.action() {
                    RecordAction::Event {
                        event: OrderEvent::Execution(_) | OrderEvent::CancelRequested,
                        ..
                    } => writer.append(record)?,
                    _ => break,
                }
                if matches!(
                    record.action(),
                    RecordAction::Event {
                        event: OrderEvent::Execution(_),
                        ..
                    }
                ) && self.scenario == Scenario::Full
                {
                    break;
                }
            }
            return Err("fixture interruption after retained report and journal prefix".into());
        }
        drop(writer);
        self.recover_inner(reviewer, lease, review)
    }

    /// Resume only journal reconciliation, never the simulated attempt.
    pub fn recover(&self, reviewer: &DurableReviewer, lease: &PortfolioLease) -> Result<Value> {
        self.recover_inner(reviewer, lease, None)
    }

    fn check_review(&self, review: Option<&Value>) -> Result<()> {
        if self.proposal.preview_digest.as_deref()
            != review.and_then(|r| r["diagnostic_sha256"].as_str())
            || self.proposal.preview_digest.is_some() != review.is_some()
        {
            return Err("reviewed sell execution requires its exact preview binding".into());
        }
        Ok(())
    }

    pub(super) fn recover_inner(
        &self,
        reviewer: &DurableReviewer,
        lease: &PortfolioLease,
        review: Option<&Value>,
    ) -> Result<Value> {
        self.check_review(review)?;
        if !fs::symlink_metadata(self.directory)?.file_type().is_dir() {
            return Err("expected regular fixture directory".into());
        }
        let risk = inspect(self.proposal, reviewer, lease)?;
        if risk["risk_state"] != "Consumed" {
            return Err("fixture approval has not been consumed".into());
        }
        if load(&self.directory.join("claim.json"))? != self.claim(&risk, review) {
            return Err("fixture claim mismatch".into());
        }
        let report = load(&self.directory.join("report.json"))?;
        let (modeled, expected) = model::model(self.proposal, self.scenario)?;
        if report != self.report(&risk, &modeled, review) {
            return Err("retained fixture report mismatch".into());
        }
        // A previous synchronization could have failed after a complete
        // file became visible. Re-sync verified evidence before completing.
        sync_evidence(&self.directory.join("claim.json"))?;
        sync_evidence(&self.directory.join("report.json"))?;
        let journal = self.directory.join("journal.bin");
        if !fs::symlink_metadata(&journal)?.file_type().is_file() {
            return Err("expected regular journal file".into());
        }
        let (mut writer, prefix) = JournalWriter::open_existing(journal, MAX_RECORDS)?;
        self.complete(&mut writer, &prefix, &expected, &report)
    }

    fn complete(
        &self,
        writer: &mut JournalWriter,
        prefix: &[ReplayRecord],
        expected: &[ReplayRecord],
        report: &Value,
    ) -> Result<Value> {
        if prefix.len() < 2 || !expected.starts_with(prefix) {
            return Err("journal has no exact durable send prefix".into());
        }
        let state = replay(NonZeroUsize::MIN, expected)?;
        let tracked = state
            .get(self.proposal.intent.order().client_order_id())
            .ok_or("missing order")?;
        let status = match tracked.status() {
            OrderStatus::Filled => "FILLED",
            OrderStatus::Cancelled => "CANCELLED",
            _ => return Err("not terminal".into()),
        };
        let settlement = &report["settlement"];
        if settlement["terminal_status"] != status
            || settlement["filled_lots"] != tracked.filled_lots()
            || settlement["canceled_lots"] != tracked.unfilled_lots()
            || settlement["unique_fills"] != tracked.execution_count()
        {
            return Err("terminal journal totals differ from retained report".into());
        }
        let receipt = json!({
            "schema": "pauli.fixture-sell-completion.v1",
            "report": report, "journal_sequence": expected.len(),
            "terminal_ready": true, "hold_retained": true,
            "actual_reserved_sell_lots": report["consumed_risk_receipt"]["reserved_sell_lots"],
            "trading_authorized": false,
        });
        let completion = self.directory.join("completion.json");
        match fs::symlink_metadata(&completion) {
            Ok(_) => {
                if prefix != expected || load(&completion)? != receipt {
                    return Err("existing completion or journal differs".into());
                }
                sync_evidence(&completion)?;
                return Ok(receipt);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        for record in &expected[prefix.len()..] {
            writer.append(record)?;
        }
        publish(&completion, &receipt)?;
        Ok(receipt)
    }
}
