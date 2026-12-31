//! Fixture ETH execution, retained report and exact-prefix recovery.
//! A consumed reservation is never released here. No live route is reachable.
mod model;
mod storage;

use super::{FreshEvidence, Proposal, Result, consume_inner, inspect};
use pauli_core::{
    journal::JournalWriter,
    lifecycle::OrderStatus,
    replay::{ReplayRecord, replay},
};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_crypto::{Policy, Snapshot};
use riskrt_pauli::durable::DurableReviewer;
use serde_json::{Value, json};
use std::{fs, num::NonZeroUsize, path::Path};

const MAX_RECORDS: usize = 8;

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
    Claimed,
    Consumed,
    Marker,
    Report,
}

pub struct FixtureExecution<'a> {
    pub directory: &'a Path,
    pub proposal: &'a Proposal,
    pub scenario: Scenario,
}

pub struct FixtureAdmission<'a> {
    pub policy: &'a Policy,
    pub risk_snapshot: &'a Snapshot,
    pub fresh: FreshEvidence<'a>,
}

impl FixtureExecution<'_> {
    fn claim(&self, risk: &Value, review: Option<&Value>) -> Value {
        // All immutable reservation fields remain part of the claim.
        let mut reservation = risk.clone();
        reservation["risk_state"] = json!("Reserved");
        reservation["consumed_at"] = Value::Null;
        let mut claim = json!({
            "schema": "pauli.fixture-eth-claim.v1",
            "mode": "OfflineOnly", "scenario": self.scenario.name(),
            "binding_id": self.proposal.binding_id(),
            "intent_fingerprint": self.proposal.fingerprint(),
            "reserved_risk_receipt": reservation, "trading_authorized": false,
        });
        if let Some(review) = review {
            claim["preview_admission"] = review.clone();
        }
        claim
    }

    fn check_review(&self, review: Option<&Value>) -> Result<()> {
        match (&self.proposal.review, review) {
            (None, None) => Ok(()),
            (Some(binding), Some(r))
                if r["diagnostic_sha256"] == binding.diagnostic
                    && r["risk_inputs_sha256"] == binding.risk_inputs =>
            {
                Ok(())
            }
            _ => Err("ETH fixture preview admission mismatch".into()),
        }
    }

    fn report(&self, risk: &Value, settlement: &Value, review: Option<&Value>) -> Value {
        json!({
            "schema": "pauli.fixture-eth-report.v1",
            "claim": self.claim(risk, review),
            "consumed_risk_receipt": risk,
            "settlement": settlement,
            "synthetic_attempts": 1,
            "submission_requests": 0, "ledger_postings": 0, "reservation_releases": 0,
        })
    }

    /// Requires an unused durable reservation and a new fixture directory.
    /// Stop points deliberately leave uncertainty, rather than retry.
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
            return Err("ETH fixture requires a fresh reserved approval".into());
        }
        let modeled = model::model(self.proposal, self.scenario)?;
        replay(NonZeroUsize::MIN, &modeled.records)?;
        storage::create(self.directory)?;
        storage::publish(
            &self.directory.join("claim.json"),
            &self.claim(&risk, review),
        )?;
        let mut writer = JournalWriter::create(self.directory.join("journal.bin"))?;
        writer.append(&modeled.records[0])?;
        if stop == StopAfter::Claimed {
            return Err("fixture interruption after claim, before consumption".into());
        }
        let consumed = consume_inner(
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
        writer.append(&modeled.records[1])?;
        if stop == StopAfter::Marker {
            return Err("fixture interruption after send marker; no retained report".into());
        }
        storage::publish(
            &self.directory.join("report.json"),
            &self.report(&consumed, &modeled.value, review),
        )?;
        if stop == StopAfter::Report {
            // Even a full-fill fixture is interrupted before the final event.
            // For passive partial/zero fills, this can retain CancelRequested.
            for record in &modeled.records[2..modeled.records.len() - 1] {
                writer.append(record)?;
            }
            return Err("fixture interruption after report and nonterminal prefix".into());
        }
        drop(writer);
        self.recover_inner(reviewer, lease, review)
    }

    /// Recover an already retained report; never produce a second response,
    /// consume another approval, apply a ledger posting or release a hold.
    pub fn recover(&self, reviewer: &DurableReviewer, lease: &PortfolioLease) -> Result<Value> {
        self.recover_inner(reviewer, lease, None)
    }

    pub(super) fn recover_inner(
        &self,
        reviewer: &DurableReviewer,
        lease: &PortfolioLease,
        review: Option<&Value>,
    ) -> Result<Value> {
        self.check_review(review)?;
        storage::directory(self.directory)?;
        let risk = inspect(self.proposal, reviewer, lease)?;
        if risk["risk_state"] != "Consumed" {
            return Err("ETH fixture approval not consumed".into());
        }
        let claim_path = self.directory.join("claim.json");
        let report_path = self.directory.join("report.json");
        if storage::load(&claim_path)? != self.claim(&risk, review) {
            return Err("retained ETH claim mismatch".into());
        }
        let report = storage::load(&report_path)?;
        let modeled = model::model(self.proposal, self.scenario)?;
        if report != self.report(&risk, &modeled.value, review) {
            return Err("retained ETH report mismatch".into());
        }
        storage::sync(&claim_path)?;
        storage::sync(&report_path)?;
        let journal = self.directory.join("journal.bin");
        storage::regular(&journal)?;
        let (mut writer, prefix) = JournalWriter::open_existing(journal, MAX_RECORDS)?;
        self.complete(&mut writer, &prefix, &modeled.records, &report)
    }

    fn complete(
        &self,
        writer: &mut JournalWriter,
        prefix: &[ReplayRecord],
        expected: &[ReplayRecord],
        report: &Value,
    ) -> Result<Value> {
        if prefix.len() < 2 || !expected.starts_with(prefix) {
            return Err("ETH journal lacks exact durable send prefix".into());
        }
        let state = replay(NonZeroUsize::MIN, expected)?;
        let tracked = state
            .get(self.proposal.intent.order().client_order_id())
            .ok_or("missing tracked ETH order")?;
        let status = match tracked.status() {
            OrderStatus::Filled => "FILLED",
            OrderStatus::Cancelled => "CANCELLED",
            _ => return Err("ETH lifecycle is not terminal".into()),
        };
        let settlement = &report["settlement"];
        if settlement["terminal_status"] != status
            || settlement["filled_lots"] != tracked.filled_lots()
            || settlement["canceled_lots"] != tracked.unfilled_lots()
            || settlement["unique_fills"] != tracked.execution_count()
        {
            return Err("ETH terminal lifecycle differs from retained report".into());
        }
        let risk = &report["consumed_risk_receipt"];
        let receipt = json!({
            "schema": "pauli.fixture-eth-completion.v1", "report": report,
            "journal_sequence": expected.len(), "terminal_ready": true,
            "hold_retained": true,
            "actual_reserved_usd_cents": risk["reserved_usd_cents"],
            "actual_reserved_sell_lots": risk["reserved_sell_lots"],
            "actual_pending_buy_lots": risk["pending_buy_lots"],
            "trading_authorized": false,
        });
        let path = self.directory.join("completion.json");
        match fs::symlink_metadata(&path) {
            Ok(_) => {
                if prefix != expected || storage::load(&path)? != receipt {
                    return Err("retained ETH terminal evidence mismatch".into());
                }
                storage::sync(&path)?;
                return Ok(receipt);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        for record in &expected[prefix.len()..] {
            writer.append(record)?;
        }
        storage::publish(&path, &receipt)?;
        Ok(receipt)
    }
}
