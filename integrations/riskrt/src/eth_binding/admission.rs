//! Preview-bound ETH fixture admission. Digests prove consistency, not provenance.
use super::{
    Controls, ETH_FIXTURE_PORTFOLIO, FreshEvidence, Inputs, Proposal, Result, economics, inspect,
    proposal::ReviewBinding,
    reserve_inner,
    simulation::{FixtureAdmission, FixtureExecution, Scenario, StopAfter},
};
use pauli_intent::{
    budget::OfflineBudget,
    decimal::ExactDecimal as D,
    eth_preview::{self as preview, Kind, VerifiedDiagnostic},
    ioc_preview::{MAX_WINDOW_MS, POLICY, Source},
    market::sell::{InventoryObservation, SellPolicy},
    spot_contract::{SpotContract, SpotProduct},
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

#[derive(Clone, Copy)]
pub struct RiskInputs<'a> {
    pub inventory: &'a InventoryObservation,
    pub policy: &'a Policy,
    pub snapshot: &'a Snapshot,
}

#[derive(Clone, Copy)]
pub struct Observation<'a> {
    pub view: &'a preview::Observation,
    pub inventory: &'a InventoryObservation,
    pub policy: &'a Policy,
    pub snapshot: &'a Snapshot,
    pub now_ms: u64,
}

pub struct PreviewAdmission {
    path: PathBuf,
    diagnostic: VerifiedDiagnostic,
    proposal: Proposal,
    policy: Policy,
    snapshot: Snapshot,
    risk_digest: String,
}

fn risk_digest(policy: &Policy, snapshot: &Snapshot) -> Result<String> {
    // Use the risk journal's canonical codec without writing a risk event.
    let bytes = encode_record(&RiskRecord {
        sequence: 1,
        event: RiskEvent::Consumed {
            approval_id: "fixture-eth-preview-risk-inputs".into(),
            fingerprint: "0".repeat(64),
            policy: policy.clone(),
            snapshot: snapshot.clone(),
            now: snapshot.observed_at,
        },
    })?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn select(
    c: &preview::Controls,
    o: &preview::Observation,
    inventory: &InventoryObservation,
    snapshot: &Snapshot,
    now_ms: u64,
) -> Result<preview::Candidate> {
    let candidate = preview::select(c, o, now_ms)?;
    let available = D::parse(&o.context.balances[0].available)?;
    let expected = if c.kind.is_buy() {
        let cash = snapshot.available_usd_cents;
        D::parse(&format!("{}.{:02}", cash / 100, cash % 100))?
    } else {
        D::parse(&inventory.available_base)?
    };
    if available != expected || inventory.observed_at_ms / 1000 < o.context.balances_observed_at {
        return Err("ETH independent funding evidence differs from fixture preview".into());
    }
    Ok(candidate)
}

fn controls(c: &preview::Controls) -> Result<Controls> {
    Ok(match c.kind {
        Kind::PassiveBuy => Controls::PassiveBuy {
            budget: OfflineBudget::from_usd(&c.amount)?,
            offset_bps: c.distance_bps.into(),
            ceiling: c.price_bound_usd.clone(),
        },
        Kind::IocBuy => Controls::IocBuy {
            budget: OfflineBudget::from_usd(&c.amount)?,
            slippage_bps: c.distance_bps,
            ceiling: c.price_bound_usd.clone(),
        },
        Kind::PassiveSell | Kind::IocSell => Controls::Sell {
            size: c.amount.clone(),
            floor: c.price_bound_usd.clone(),
            policy: if c.kind.is_passive() {
                SellPolicy::Passive {
                    offset_bps: c.distance_bps.into(),
                }
            } else {
                SellPolicy::Ioc {
                    slippage_bps: c.distance_bps,
                }
            },
        },
    })
}

fn same_plan(p: &Proposal, selected: &preview::Candidate) -> Result<()> {
    let c = selected.plan();
    let e = &p.economics;
    let plan = p.plan();
    if e.lots != c.quantity_lots
        || e.ticks != c.limit_ticks
        || e.post_only != c.kind.is_passive()
        || (e.side == pauli_core::Side::Buy) != c.kind.is_buy()
        || plan["base_size"] != c.base_size
        || plan["limit_usd"] != c.limit_usd
        || D::parse(
            plan["limit_notional_usd"]
                .as_str()
                .ok_or("missing notional")?,
        )? != D::parse(&c.limit_notional_usd)?
        || c.modeled_total_reserve_cents.map(u128::from) != c.kind.is_buy().then_some(e.cash)
    {
        return Err("ETH reviewed preview differs from risk plan".into());
    }
    Ok(())
}

impl PreviewAdmission {
    /// Explicit logical identity remains stable across changed previews.
    /// All input digests are independently supplied, not trusted as authority.
    pub fn load(
        path: &Path,
        digest: &str,
        logical_id: &str,
        expected: &preview::Controls,
        risk: RiskInputs<'_>,
    ) -> Result<Self> {
        let diagnostic = preview::load_verified(path)?;
        let c = diagnostic.capture();
        if diagnostic.sha256() != digest
            || &c.controls != expected
            || expected.portfolio_id != ETH_FIXTURE_PORTFOLIO
            || !matches!(c.source, Source::Fixture)
        {
            return Err("ETH reviewed digest, controls or fixture scope mismatch".into());
        }
        let selected = select(
            expected,
            &c.final_observation,
            risk.inventory,
            risk.snapshot,
            c.finished_at_ms,
        )?;
        let valid_until = c
            .finished_at_ms
            .checked_add(5000)
            .ok_or("ETH expiry overflow")?
            .min(
                c.selected_at_ms
                    .checked_add(MAX_WINDOW_MS)
                    .ok_or("ETH window overflow")?,
            )
            / 1000;
        let risk_digest = risk_digest(risk.policy, risk.snapshot)?;
        let market = &c.final_observation.market;
        let proposal = Proposal::build_inner(
            &SpotContract::from_public(SpotProduct::Eth, &market.product)?,
            market,
            risk.inventory,
            Inputs {
                logical_id,
                leg_id: "spot",
                now_ms: c.finished_at_ms,
                valid_until,
                market_policy: POLICY,
                controls: controls(expected)?,
            },
            Some(ReviewBinding {
                diagnostic: digest.into(),
                risk_inputs: risk_digest.clone(),
            }),
        )?;
        same_plan(&proposal, &selected)?;
        economics(
            &proposal,
            risk.policy,
            risk.snapshot,
            c.finished_at_ms / 1000,
        )?;
        Ok(Self {
            path: path.to_owned(),
            diagnostic,
            proposal,
            policy: risk.policy.clone(),
            snapshot: risk.snapshot.clone(),
            risk_digest,
        })
    }

    fn verify_retained(&self) -> Result<()> {
        if preview::verify(&self.path)? != self.diagnostic.sha256() {
            return Err("retained ETH diagnostic changed".into());
        }
        Ok(())
    }

    fn wrap(&self, risk: Value) -> Value {
        json!({
            "schema": "pauli.fixture-eth-preview-risk.v1",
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
        self.proposal.clock(now_ms)?;
        same_plan(
            &self.proposal,
            &select(
                &c.controls,
                &c.final_observation,
                &self.proposal.inventory,
                &self.snapshot,
                now_ms,
            )?,
        )?;
        Ok(self.wrap(reserve_inner(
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

    fn review(&self, risk: &Value, o: Observation<'_>) -> Result<Value> {
        self.verify_retained()?;
        let c = self.diagnostic.capture();
        let prior = &c.final_observation;
        let current = o.view;
        let issued = risk["issued_at"].as_u64().ok_or("missing ETH issue time")?;
        let expires = risk["expires_at"].as_u64().ok_or("missing ETH expiry")?;
        let now = self.proposal.clock(o.now_ms)?;
        if now >= expires
            || o.policy != &self.policy
            || o.snapshot != &self.snapshot
            || risk["policy_version"] != o.policy.version
            || risk["snapshot_version"] != o.snapshot.version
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
                "fresh independent ETH observations or exact reserved risk inputs required".into(),
            );
        }
        same_plan(
            &self.proposal,
            &select(&c.controls, current, o.inventory, o.snapshot, o.now_ms)?,
        )?;
        self.proposal
            .revalidate(&current.market, o.inventory, o.now_ms)?;
        economics(&self.proposal, o.policy, o.snapshot, now)?;
        Ok(json!({
            "schema": "pauli.fixture-eth-preview-admission.v1",
            "diagnostic_sha256": self.diagnostic.sha256(),
            "risk_inputs_sha256": self.risk_digest,
            "controls": c.controls, "view": current, "inventory": o.inventory,
            "observed_at_ms": o.now_ms,
            "risk_policy_version": o.policy.version, "risk_snapshot_version": o.snapshot.version,
            "authenticated_provenance_verified": false, "trading_authorized": false,
        }))
    }

    pub fn execute(
        &self,
        directory: &Path,
        scenario: Scenario,
        reviewer: &mut DurableReviewer,
        lease: &PortfolioLease,
        o: Observation<'_>,
        stop: StopAfter,
    ) -> Result<Value> {
        let risk = inspect(&self.proposal, reviewer, lease)?;
        if risk["risk_state"] != "Reserved" {
            return Err("ETH preview-bound approval not reserved".into());
        }
        let review = self.review(&risk, o)?;
        reviewer.registry().clone().consume(
            self.proposal.approval_id.as_str(),
            &self.proposal.fingerprint(),
            o.policy,
            o.snapshot,
            o.now_ms / 1000,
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
                policy: o.policy,
                risk_snapshot: o.snapshot,
                fresh: FreshEvidence {
                    market: &o.view.market,
                    inventory: o.inventory,
                    now_ms: o.now_ms,
                },
            },
            stop,
            Some(&review),
        )
    }

    /// Replay the original admission observation, never the current clock.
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
            return Err("retained ETH admission time differs from durable consumption".into());
        }
        let review = self.review(&risk, retained)?;
        FixtureExecution {
            directory,
            proposal: &self.proposal,
            scenario,
        }
        .recover_inner(reviewer, lease, Some(&review))
    }
}
