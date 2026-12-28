//! Preview-bound fictional sell admission; no transport or live authority.
use super::{
    FreshSellEvidence, Result, SELL_FIXTURE_PORTFOLIO, SellProposal, SellProposalInputs, economics,
    inspect, reserve,
    simulation::{FixtureAdmission, FixtureExecution, Scenario, StopAfter},
};
use pauli_intent::{
    decimal::ExactDecimal as D,
    ioc_preview::{MAX_WINDOW_MS, POLICY, Source},
    market::sell::{InventoryObservation, SellControls, SellPolicy},
    sell_preview::{self as preview, Controls, Kind, VerifiedDiagnostic},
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
use std::path::{Path, PathBuf};

/// Original, independently supplied fictional risk evidence. A View-only
/// diagnostic is not a settled inventory proof.
#[derive(Clone, Copy)]
pub struct RiskInputs<'a> {
    pub inventory: &'a InventoryObservation,
    pub policy: &'a Policy,
    pub snapshot: &'a Snapshot,
}

/// Independent new observation and unchanged reserved risk inputs. On recovery
/// supply the original admission observations and timestamp, not the live clock.
#[derive(Clone, Copy)]
pub struct Observation<'a> {
    pub view: &'a preview::Observation,
    pub inventory: &'a InventoryObservation,
    pub policy: &'a Policy,
    pub risk_snapshot: &'a Snapshot,
    pub now_ms: u64,
}

pub struct PreviewAdmission {
    diagnostic: VerifiedDiagnostic,
    path: PathBuf,
    proposal: SellProposal,
    policy: Policy,
    snapshot: Snapshot,
    risk_digest: String,
}

// Riskrt's canonical codec commits the full inputs, not merely version numbers.
// These dummy identifiers are domain-local and are never journaled.
fn risk_digest(policy: &Policy, snapshot: &Snapshot) -> Result<String> {
    let bytes = encode_record(&RiskRecord {
        sequence: 1,
        event: RiskEvent::Consumed {
            approval_id: "fixture-sell-preview-risk-inputs".into(),
            fingerprint: "0".repeat(64),
            policy: policy.clone(),
            snapshot: snapshot.clone(),
            now: snapshot.observed_at,
        },
    })?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn check_inventory(
    controls: &Controls,
    view: &preview::Observation,
    inventory: &InventoryObservation,
    now_ms: u64,
) -> Result<preview::Candidate> {
    let selected = preview::select(controls, view, now_ms)?;
    let p = selected.plan();
    if inventory.product_id != p.product_id
        || inventory.base_currency != "BTC"
        || !inventory.complete_and_idle
        || inventory.observed_at_ms < p.inventory_observed_at_ms
        || now_ms
            .checked_sub(inventory.observed_at_ms)
            .is_none_or(|age| age > POLICY.max_quote_age_ms)
        || D::parse(&inventory.available_base)? != D::parse(&p.available_base)?
        || D::parse(&inventory.settled_base)?
            .compare(D::parse(&inventory.available_base)?)?
            .is_lt()
    {
        return Err("independent fictional inventory disagrees with reviewed available BTC".into());
    }
    Ok(selected)
}

impl PreviewAdmission {
    pub fn load(
        path: &Path,
        digest: &str,
        controls: &Controls,
        risk: RiskInputs<'_>,
    ) -> Result<Self> {
        let diagnostic = preview::load_verified(path)?;
        let c = diagnostic.capture();
        if diagnostic.sha256() != digest
            || &c.controls != controls
            || controls.portfolio_id != SELL_FIXTURE_PORTFOLIO
            || !matches!(c.source, Source::Fixture)
        {
            return Err("reviewed digest, controls or fixture scope mismatch".into());
        }
        let selected = check_inventory(
            controls,
            &c.final_observation,
            risk.inventory,
            c.finished_at_ms,
        )?;
        let valid_until = c
            .finished_at_ms
            .checked_add(5000)
            .ok_or("deadline overflow")?
            .min(
                c.selected_at_ms
                    .checked_add(MAX_WINDOW_MS)
                    .ok_or("deadline overflow")?,
            )
            / 1000;
        let risk_digest = risk_digest(risk.policy, risk.snapshot)?;
        let order_policy = match controls.kind {
            Kind::Passive => SellPolicy::Passive {
                offset_bps: controls.distance_bps.into(),
            },
            Kind::Ioc => SellPolicy::Ioc {
                slippage_bps: controls.distance_bps,
            },
        };
        let proposal = SellProposal::build_reviewed(
            &c.final_observation.market,
            risk.inventory,
            SellProposalInputs {
                logical_proposal_id: digest,
                leg_id: "preview-sell-spot",
                observed_at_ms: c.finished_at_ms,
                valid_until,
                market_policy: POLICY,
                controls: SellControls {
                    base_size: &controls.base_size,
                    hard_floor_usd: &controls.hard_floor_usd,
                    order_policy,
                },
            },
            digest,
            &risk_digest,
        )?;
        // Only settled quantity and independently collected timestamp may
        // differ from the diagnostic's available-only projection.
        let mut comparable = selected.plan().clone();
        comparable.settled_base = proposal.plan().settled_base.clone();
        comparable.inventory_observed_at_ms = proposal.plan().inventory_observed_at_ms;
        if &comparable != proposal.plan() {
            return Err("reviewed preview and risk sell plan differ".into());
        }
        economics(
            &proposal,
            risk.policy,
            risk.snapshot,
            c.finished_at_ms / 1000,
        )?;
        Ok(Self {
            diagnostic,
            path: path.to_owned(),
            proposal,
            policy: risk.policy.clone(),
            snapshot: risk.snapshot.clone(),
            risk_digest,
        })
    }

    fn verify_retained(&self) -> Result<()> {
        if preview::verify(&self.path)? != self.diagnostic.sha256() {
            return Err("retained sell diagnostic changed".into());
        }
        Ok(())
    }

    fn wrap(&self, risk: Value) -> Value {
        json!({
            "schema": "pauli.fixture-sell-preview-risk.v1",
            "diagnostic_sha256": self.diagnostic.sha256(),
            "risk_inputs_sha256": self.risk_digest,
            "diagnostic_checks_passed": true,
            "authenticated_provenance_verified": false,
            "trading_authorized": false,
            "submission_requests": 0,
            "risk": risk,
        })
    }

    pub fn reserve(
        &self,
        reviewer: &mut DurableReviewer,
        lease: &PortfolioLease,
        now_ms: u64,
    ) -> Result<Value> {
        self.verify_retained()?;
        let c = self.diagnostic.capture();
        self.proposal.check_clock(now_ms)?;
        check_inventory(
            &c.controls,
            &c.final_observation,
            &self.proposal.inventory,
            now_ms,
        )?;
        Ok(self.wrap(reserve(
            &self.proposal,
            reviewer,
            lease,
            &self.policy,
            &self.snapshot,
            now_ms,
        )?))
    }

    pub fn inspect(&self, reviewer: &DurableReviewer, lease: &PortfolioLease) -> Result<Value> {
        self.verify_retained()?;
        Ok(self.wrap(inspect(&self.proposal, reviewer, lease)?))
    }

    fn review(&self, risk: &Value, o: &Observation<'_>) -> Result<Value> {
        self.verify_retained()?;
        let c = self.diagnostic.capture();
        let prior = &c.final_observation;
        let current = &o.view;
        let issued = risk["issued_at"].as_u64().ok_or("missing issue time")?;
        let expires = risk["expires_at"].as_u64().ok_or("missing expiry")?;
        let now = self.proposal.check_clock(o.now_ms)?;
        if now >= expires
            || o.policy != &self.policy
            || o.risk_snapshot != &self.snapshot
            || risk["risk_policy_version"] != o.policy.version
            || risk["risk_snapshot_version"] != o.risk_snapshot.version
            || current.account_id != prior.account_id
            || current.context.product != prior.context.product
            || current.context.binding != prior.context.binding
            || current.context.balances != prior.context.balances
            || current.market.book.requested_at_ms / 1000 <= issued
            || current.market.book.requested_at_ms <= c.finished_at_ms
            || current.market.book.venue_time_ms <= prior.market.book.venue_time_ms
            || current.market.book.received_at_ms <= prior.market.book.received_at_ms
            || o.inventory.observed_at_ms / 1000 <= issued
            || o.inventory.observed_at_ms <= self.proposal.inventory.observed_at_ms
            || [
                (
                    current.context.product_observed_at,
                    prior.context.product_observed_at,
                ),
                (
                    current.context.permissions_observed_at,
                    prior.context.permissions_observed_at,
                ),
                (
                    current.context.balances_observed_at,
                    prior.context.balances_observed_at,
                ),
            ]
            .iter()
            .any(|(new, old)| *new <= issued || new <= old)
        {
            return Err(
                "fresh independent sell observations or exact reserved risk inputs required".into(),
            );
        }
        check_inventory(&c.controls, current, o.inventory, o.now_ms)?;
        self.proposal
            .revalidate(&current.market, o.inventory, o.now_ms)?;
        economics(&self.proposal, o.policy, o.risk_snapshot, now)?;
        Ok(json!({
            "schema": "pauli.fixture-sell-preview-admission.v1",
            "diagnostic_sha256": self.diagnostic.sha256(),
            "risk_inputs_sha256": self.risk_digest,
            "controls": c.controls,
            "view": current,
            "inventory": o.inventory,
            "observed_at_ms": o.now_ms,
            "risk_policy_version": o.policy.version,
            "risk_snapshot_version": o.risk_snapshot.version,
            "authenticated_provenance_verified": false,
            "trading_authorized": false,
        }))
    }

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
            return Err("preview-bound sell approval already consumed or unavailable".into());
        }
        let review = self.review(&risk, &observation)?;
        // Non-mutating trial before even creating the execution directory.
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
                fresh: FreshSellEvidence {
                    market: &observation.view.market,
                    inventory: observation.inventory,
                    now_ms: observation.now_ms,
                },
            },
            stop,
            Some(&review),
        )
    }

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
            return Err("retained sell admission time differs from durable consumption".into());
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
