//! Preview-bound fixture admission. No live credentials, transport or authority.
use super::{
    IOC_FIXTURE_PORTFOLIO, IocProposal, IocProposalInputs, Result, economics, inspect, reserve,
    simulation::{FixtureAdmission, FixtureExecution, Scenario, StopAfter},
};
use pauli_intent::{
    budget::OfflineBudget,
    context::PreflightContext,
    decimal::ExactDecimal,
    ioc_preview::{self as preview, Controls, Source, VerifiedDiagnostic},
    market::ioc::Snapshot as MarketSnapshot,
};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_crypto::{
    Policy, Snapshot,
    codec::encode_record,
    event::{RiskEvent, RiskRecord},
};
use riskrt_pauli::durable::DurableReviewer;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;

/// Immutable reviewed controls and evidence digest, in a separate identity domain.
pub struct PreviewAdmission {
    diagnostic: VerifiedDiagnostic,
    proposal: IocProposal,
}

/// On recovery supply the original admission observations and time, not
/// current market data or a new authorization.
#[derive(Clone, Copy)]
pub struct Observation<'a> {
    pub context: &'a PreflightContext,
    pub market: &'a MarketSnapshot,
    pub policy: &'a Policy,
    pub risk_snapshot: &'a Snapshot,
    pub now_ms: u64,
}

impl PreviewAdmission {
    pub fn load(path: &Path, digest: &str, controls: &Controls) -> Result<Self> {
        if !std::fs::symlink_metadata(path)?.file_type().is_file() {
            return Err("expected regular diagnostic file".into());
        }
        let diagnostic = preview::load_verified(path)?;
        let c = diagnostic.capture();
        if diagnostic.sha256() != digest
            || &c.controls != controls
            || controls.portfolio_id != IOC_FIXTURE_PORTFOLIO
            || !matches!(c.source, Source::Fixture)
        {
            return Err("reviewed digest, controls or fixture scope mismatch".into());
        }
        let logical = format!(
            "{:x}",
            Sha256::digest(format!("pauli.fixture-ioc-preview-admission.v1:{digest}"))
        );
        let valid_until = c
            .finished_at_ms
            .checked_add(5000)
            .ok_or("deadline overflow")?
            .min(
                c.selected_at_ms
                    .checked_add(preview::MAX_WINDOW_MS)
                    .ok_or("deadline overflow")?,
            )
            / 1000;
        let proposal = IocProposal::build_reviewed(
            &c.initial_market,
            IocProposalInputs {
                logical_proposal_id: &logical,
                leg_id: "preview-ioc-spot",
                observed_at_ms: c.selected_at_ms,
                valid_until,
                market_policy: preview::POLICY,
                budget: OfflineBudget::from_usd(&controls.budget_usd)?,
                slippage_bps: controls.slippage_bps,
                hard_ceiling_usd: &controls.ceiling_usd,
            },
            digest,
        )?;
        let selected = preview::select(
            controls,
            &c.initial_context,
            &c.initial_market,
            c.selected_at_ms,
        )?;
        if selected.plan() != proposal.plan() {
            return Err("reviewed preview and risk plan differ".into());
        }
        Ok(Self {
            diagnostic,
            proposal,
        })
    }

    fn wrap(&self, risk: Value) -> Value {
        json!({
            "schema": "pauli.fixture-ioc-preview-risk.v1",
            "diagnostic_sha256": self.diagnostic.sha256(),
            "diagnostic_checks_passed": true,
            "authenticated_provenance_verified": false,
            "trading_authorized": false,
            "submission_requests": 0,
            "risk": risk,
        })
    }

    fn check(&self, o: &Observation<'_>) -> Result<()> {
        let c = self.diagnostic.capture();
        let now = self.proposal.check_clock(o.now_ms)?;
        if o.now_ms < c.finished_at_ms
            || o.context.product != c.final_context.product
            || o.context.binding != c.final_context.binding
            || o.risk_snapshot.observed_at < c.finished_at_ms / 1000
        {
            return Err("diagnostic clock, product, scope or risk observation mismatch".into());
        }
        preview::select(&c.controls, o.context, o.market, o.now_ms)?;
        self.proposal.check_market(o.market, o.now_ms)?;
        economics(&self.proposal, o.policy, o.risk_snapshot, now)?;
        let cash = o.risk_snapshot.available_usd_cents;
        if ExactDecimal::parse(&format!("{}.{:02}", cash / 100, cash % 100))?
            .compare(ExactDecimal::parse(&o.context.balances[0].available)?)?
            .is_gt()
        {
            return Err("risk cash exceeds independently observed available USD".into());
        }
        Ok(())
    }

    pub fn reserve(
        &self,
        reviewer: &mut DurableReviewer,
        lease: &PortfolioLease,
        policy: &Policy,
        snapshot: &Snapshot,
        now_ms: u64,
    ) -> Result<Value> {
        let c = self.diagnostic.capture();
        self.check(&Observation {
            context: &c.final_context,
            market: &c.final_market,
            policy,
            risk_snapshot: snapshot,
            now_ms,
        })?;
        Ok(self.wrap(reserve(
            &self.proposal,
            reviewer,
            lease,
            policy,
            snapshot,
            now_ms,
        )?))
    }

    pub fn inspect(&self, reviewer: &DurableReviewer, lease: &PortfolioLease) -> Result<Value> {
        Ok(self.wrap(inspect(&self.proposal, reviewer, lease)?))
    }

    fn review(&self, risk: &Value, o: &Observation<'_>) -> Result<Value> {
        let c = self.diagnostic.capture();
        let issued = risk["issued_at"].as_u64().ok_or("missing issue time")?;
        let expires = risk["expires_at"].as_u64().ok_or("missing expiry")?;
        if o.now_ms / 1000 >= expires
            || o.market.book.requested_at_ms / 1000 <= issued
            || o.market.book.requested_at_ms <= c.finished_at_ms
            || o.market.book.venue_time_ms <= c.final_market.book.venue_time_ms
            || o.market.book.received_at_ms <= c.final_market.book.received_at_ms
            || [
                o.context.product_observed_at,
                o.context.permissions_observed_at,
                o.context.balances_observed_at,
            ]
            .iter()
            .any(|t| *t <= issued)
            || risk["risk_policy_version"] != o.policy.version
            || risk["risk_snapshot_version"] != o.risk_snapshot.version
        {
            return Err(
                "fresh independent admission observations or original risk versions required"
                    .into(),
            );
        }
        self.check(o)?;
        // Hash the complete risk inputs using riskrt's canonical event codec.
        // Sequence one here is a domain-local encoding convention, not a
        // claim about the actual journal sequence.
        let encoded = encode_record(&RiskRecord {
            sequence: 1,
            event: RiskEvent::Consumed {
                approval_id: self.proposal.approval_id.as_str().into(),
                fingerprint: self.proposal.fingerprint(),
                policy: o.policy.clone(),
                snapshot: o.risk_snapshot.clone(),
                now: o.now_ms / 1000,
            },
        })?;
        Ok(json!({
            "schema": "pauli.fixture-ioc-preview-admission.v1",
            "diagnostic_sha256": self.diagnostic.sha256(),
            "controls": c.controls,
            "context": o.context, "market": o.market,
            "observed_at_ms": o.now_ms,
            "risk_policy_version": o.policy.version,
            "risk_snapshot_version": o.risk_snapshot.version,
            "risk_available_usd_cents": o.risk_snapshot.available_usd_cents.to_string(),
            "risk_consumption_evidence_sha256": format!("{:x}", Sha256::digest(encoded)),
            "authenticated_provenance_verified": false,
            "trading_authorized": false,
        }))
    }

    /// Only an unconsumed approval may enter the synthetic send path.
    /// Riskrt still rechecks the original policy and snapshot at consumption.
    pub fn execute(
        &self,
        directory: &Path,
        scenario: Scenario,
        reviewer: &mut DurableReviewer,
        lease: &PortfolioLease,
        observation: Observation<'_>,
        stop: StopAfter,
    ) -> Result<Value> {
        let risk = inspect(&self.proposal, reviewer, lease)?;
        if risk["risk_state"] != "Reserved" {
            return Err("preview-bound approval already consumed or unavailable".into());
        }
        let review = self.review(&risk, &observation)?;
        // A non-mutating trial of the exact registry transition catches
        // changed same-version risk inputs before creating the attempt.
        reviewer.registry().clone().consume(
            self.proposal.approval_id.as_str(),
            &self.proposal.fingerprint(),
            observation.policy,
            observation.risk_snapshot,
            observation.now_ms / 1000,
        )?;
        FixtureExecution {
            directory,
            proposal: &self.proposal,
            scenario,
        }
        .execute_inner(
            reviewer,
            lease,
            FixtureAdmission {
                policy: observation.policy,
                risk_snapshot: observation.risk_snapshot,
                fresh: observation.market,
                now_ms: observation.now_ms,
            },
            stop,
            Some(&review),
        )
    }

    /// Replay with retained admission, even after expiry. No new consumption,
    /// repricing, synthetic attempt or release.
    pub fn recover(
        &self,
        directory: &Path,
        scenario: Scenario,
        reviewer: &DurableReviewer,
        lease: &PortfolioLease,
        retained: Observation<'_>,
    ) -> Result<Value> {
        let risk = inspect(&self.proposal, reviewer, lease)?;
        if risk["risk_state"] != "Consumed" || risk["consumed_at"] != retained.now_ms / 1000 {
            return Err("retained admission time differs from durable consumption".into());
        }
        let review = self.review(&risk, &retained)?;
        FixtureExecution {
            directory,
            proposal: &self.proposal,
            scenario,
        }
        .recover_inner(reviewer, lease, Some(&review))
    }
}
