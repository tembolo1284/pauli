//! Synthetic preview-bound risk admission. No venue transport or live claims.
use std::error::Error;
use std::path::Path;

use pauli_intent::budget::OfflineBudget;
use pauli_intent::context::PreflightContext;
use pauli_intent::decimal::ExactDecimal;
use pauli_intent::market::passive::PassiveSnapshot;
use pauli_intent::passive_preview::{self as preview, Controls, Source, VerifiedDiagnostic};
use pauli_submit::account_lock::PortfolioLease;
use riskrt_crypto::{Policy, Snapshot};
use riskrt_pauli::durable::DurableReviewer;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::policy_binding::{self, OfflinePolicyProposal, ProposalInputs};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
pub const FIXTURE_PORTFOLIO: &str = "11111111-1111-1111-1111-111111111111";

/// All inputs are retained under the verified diagnostic digest. Deterministic
/// order and approval IDs prevent another reservation for the same diagnostic
/// within the same authoritative journal. Never use a live journal.
pub struct PreviewAuthorization {
    diagnostic: VerifiedDiagnostic,
    proposal: OfflinePolicyProposal,
}

fn identity(domain: &str, digest: &str) -> String {
    format!(
        "{:x}",
        Sha256::digest(format!("pauli.preview-risk.v1:{domain}:{digest}"))
    )
}

impl PreviewAuthorization {
    /// Expected digest and controls must come from the independent review,
    /// not from the untrusted file under review.
    pub fn load(path: &Path, expected_digest: &str, expected: &Controls) -> Result<Self> {
        let diagnostic = preview::load_verified(path)?;
        let c = diagnostic.capture();
        if diagnostic.sha256() != expected_digest
            || &c.controls != expected
            || !matches!(c.source, Source::Fixture)
            || expected.portfolio_id != FIXTURE_PORTFOLIO
        {
            return Err("diagnostic review mismatch or non-fictional provenance".into());
        }
        let valid_until = c
            .finished_at_ms
            .checked_add(5000)
            .ok_or("diagnostic deadline overflow")?
            .min(
                c.selected_at_ms
                    .checked_add(preview::MAX_WINDOW_MS)
                    .ok_or("diagnostic deadline overflow")?,
            )
            / 1000;
        let logical = identity("proposal", expected_digest);
        let order = identity("order", expected_digest);
        let approval = identity("approval", expected_digest);
        let proposal = OfflinePolicyProposal::build(
            &c.initial_market,
            ProposalInputs {
                logical_proposal_id: &logical,
                leg_id: "fixture-spot",
                client_order_id: &order,
                approval_id: &approval,
                portfolio_id: FIXTURE_PORTFOLIO,
                observed_at_ms: c.selected_at_ms,
                valid_until,
                market_policy: preview::POLICY,
                budget: OfflineBudget::from_usd(&expected.budget_usd)?,
                offset_bps: expected.offset_bps,
                hard_ceiling_usd: &expected.ceiling_usd,
            },
        )?;
        let selected = preview::select(
            expected,
            &c.initial_context,
            &c.initial_market,
            c.selected_at_ms,
        )?;
        if selected.plan() != proposal.plan() {
            return Err("risk plan differs from reviewed preview".into());
        }
        Ok(Self {
            diagnostic,
            proposal,
        })
    }

    fn wrap(&self, receipt: Value) -> Value {
        json!({
            "schema": "pauli.fixture-preview-risk-receipt.v1",
            "diagnostic_sha256": self.diagnostic.sha256(),
            "diagnostic_checks_passed": true,
            "authenticated_provenance_verified": false,
            "trading_authorized": false,
            "submission_requests": 0,
            "risk": receipt,
        })
    }

    fn check(
        &self,
        context: &PreflightContext,
        market: &PassiveSnapshot,
        snapshot: &Snapshot,
        now_ms: u64,
    ) -> Result<()> {
        let c = self.diagnostic.capture();
        if now_ms < c.finished_at_ms
            || context.product != c.final_context.product
            || context.binding != c.final_context.binding
            || market.product != c.final_market.product
        {
            return Err("clock, scope or product changed".into());
        }
        let fresh = preview::select(&c.controls, context, market, now_ms)?;
        let a = self.proposal.plan();
        let b = fresh.plan();
        if a.limit_usd != b.limit_usd
            || a.quantity_lots != b.quantity_lots
            || a.modeled_total_reserve_cents != b.modeled_total_reserve_cents
        {
            return Err("reviewed economics changed; no repricing".into());
        }
        // The independently supplied risk cash view may be conservative, but
        // must not exceed the independently checked venue available balance.
        let cents = snapshot.available_usd_cents;
        let cash = ExactDecimal::parse(&format!("{}.{:02}", cents / 100, cents % 100))?;
        if cash
            .compare(ExactDecimal::parse(&context.balances[0].available)?)?
            .is_gt()
        {
            return Err("risk cash exceeds available balance".into());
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
        self.check(&c.final_context, &c.final_market, snapshot, now_ms)?;
        if snapshot.observed_at < c.finished_at_ms / 1000 {
            return Err("risk snapshot predates diagnostic completion".into());
        }
        Ok(self.wrap(policy_binding::reserve(
            &self.proposal,
            reviewer,
            lease,
            policy,
            snapshot,
            now_ms,
        )?))
    }

    /// Fresh observations must be independent of the diagnostic and later than
    /// the reservation. The original risk policy/snapshot still own approval.
    /// No prepared order, release, or posting is returned.
    pub fn consume(
        &self,
        reviewer: &mut DurableReviewer,
        lease: &PortfolioLease,
        policy: &Policy,
        snapshot: &Snapshot,
        observation: (&PreflightContext, &PassiveSnapshot),
        now_ms: u64,
    ) -> Result<Value> {
        let (context, market) = observation;
        let receipt = policy_binding::inspect(&self.proposal, reviewer, lease)?;
        let issued = receipt["issued_at"].as_u64().ok_or("missing issue time")?;
        let c = self.diagnostic.capture();
        if market.book.requested_at_ms / 1000 <= issued
            || market.book.venue_time_ms <= c.final_market.book.venue_time_ms
            || market.book.received_at_ms <= c.final_market.book.received_at_ms
            || [
                context.product_observed_at,
                context.permissions_observed_at,
                context.balances_observed_at,
            ]
            .iter()
            .any(|t| *t <= issued)
        {
            return Err("fresh independent portfolio and market observations required".into());
        }
        self.check(context, market, snapshot, now_ms)?;
        Ok(self.wrap(policy_binding::consume(
            &self.proposal,
            reviewer,
            lease,
            policy,
            snapshot,
            market,
            now_ms,
        )?))
    }

    pub fn inspect(&self, reviewer: &DurableReviewer, lease: &PortfolioLease) -> Result<Value> {
        Ok(self.wrap(policy_binding::inspect(&self.proposal, reviewer, lease)?))
    }
}
