//! Immutable, reconstructible fixture IOC identity.
use std::error::Error;

use pauli_core::{ClientOrderId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce};
use pauli_intent::budget::OfflineBudget;
use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::intent::OrderIntent;
use pauli_intent::market::MarketPolicy;
use pauli_intent::market::ioc::Snapshot;
use pauli_intent::market::ioc_policy::OfflineIocBuyPlan;
use riskrt_crypto::approval::MAX_APPROVAL_LIFETIME_SECONDS;
use riskrt_pauli::durable::ioc_fixture::IOC_FIXTURE_PORTFOLIO;
use serde_json::json;
use sha2::{Digest, Sha256};

pub struct IocProposalInputs<'a> {
    pub logical_proposal_id: &'a str,
    pub leg_id: &'a str,
    pub observed_at_ms: u64,
    pub valid_until: u64,
    pub market_policy: MarketPolicy,
    pub budget: OfflineBudget,
    pub slippage_bps: u16,
    pub hard_ceiling_usd: &'a str,
}

#[derive(Debug)]
pub struct IocProposal {
    pub(super) intent: OrderIntent,
    pub(super) approval_id: ClientOrderId,
    pub(super) plan: OfflineIocBuyPlan,
    pub(super) valid_until: u64,
    pub(super) original: Snapshot,
    policy: MarketPolicy,
    budget: OfflineBudget,
}

impl IocProposal {
    pub fn build(
        original: &Snapshot,
        inputs: IocProposalInputs<'_>,
    ) -> Result<Self, Box<dyn Error>> {
        Self::build_inner(original, inputs, None)
    }

    // A separate identity domain prevents ordinary fixture proposals from
    // accidentally inheriting preview-bound risk authority.
    pub(super) fn build_reviewed(
        original: &Snapshot,
        inputs: IocProposalInputs<'_>,
        digest: &str,
    ) -> Result<Self, Box<dyn Error>> {
        Self::build_inner(original, inputs, Some(digest))
    }

    fn build_inner(
        original: &Snapshot,
        inputs: IocProposalInputs<'_>,
        preview_digest: Option<&str>,
    ) -> Result<Self, Box<dyn Error>> {
        let ttl = inputs
            .valid_until
            .checked_sub(inputs.observed_at_ms / 1000)
            .ok_or("IOC deadline precedes observation")?;
        if ttl == 0 || ttl > MAX_APPROVAL_LIFETIME_SECONDS {
            return Err("invalid IOC proposal lifetime".into());
        }
        let logical = ClientOrderId::new(inputs.logical_proposal_id)?;
        let leg = ClientOrderId::new(inputs.leg_id)?;
        let policy = inputs.market_policy;
        let plan = original.plan_offline(
            inputs.observed_at_ms,
            policy,
            inputs.budget,
            inputs.slippage_bps,
            inputs.hard_ceiling_usd,
        )?;
        // Stable order and approval IDs for one logical proposal/leg,
        // even if a caller attempts to change budget or price controls.
        let key = match preview_digest {
            Some(digest) => json!([
                IOC_FIXTURE_PORTFOLIO,
                "preview-bound-v1",
                digest,
                logical.as_str(),
                leg.as_str()
            ]),
            None => json!([IOC_FIXTURE_PORTFOLIO, logical.as_str(), leg.as_str()]),
        };
        let id = |domain: &str| -> Result<ClientOrderId, Box<dyn Error>> {
            let bytes = serde_json::to_vec(&json!([domain, key]))?;
            Ok(ClientOrderId::new(format!("{:x}", Sha256::digest(bytes)))?)
        };
        let order_id = id("pauli.fixture-ioc-order.v1")?;
        let approval_id = id("pauli.fixture-ioc-approval.v1")?;
        let binding = json!({
            "schema": "pauli.offline-ioc-risk-binding.v1",
            "logical_key": key,
            "order_id": order_id.as_str(),
            "approval_id": approval_id.as_str(),
            "valid_until": inputs.valid_until,
            "plan": plan,
            "original": original,
            "market_policy": {
                "max_quote_age_ms": policy.max_quote_age_ms,
                "max_round_trip_ms": policy.max_round_trip_ms,
                "max_future_skew_ms": policy.max_future_skew_ms,
                "max_spread_basis_points": policy.max_spread_basis_points,
            }
        });
        let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&binding)?));
        let identity = ExecutionIdentity::new(&digest, leg.as_str(), IOC_FIXTURE_PORTFOLIO)?;
        let spec = original.product.instrument_spec()?;
        let order = NewOrder::new(
            order_id,
            spec.id().clone(),
            Side::Buy,
            Quantity::new(plan.quantity_lots)?,
            OrderKind::Limit {
                price: PriceTicks::new(plan.limit_ticks)?,
            },
            TimeInForce::ImmediateOrCancel,
        );
        let intent = OrderIntent::new(identity, order, spec, false)?;
        Ok(Self {
            intent,
            approval_id,
            plan,
            valid_until: inputs.valid_until,
            original: original.clone(),
            policy,
            budget: inputs.budget,
        })
    }

    pub fn plan(&self) -> &OfflineIocBuyPlan {
        &self.plan
    }
    pub fn binding_id(&self) -> &str {
        self.intent.identity().proposal_id().as_str()
    }
    pub fn fingerprint(&self) -> String {
        self.intent.fingerprint().to_string()
    }

    pub(super) fn check_clock(&self, now_ms: u64) -> Result<u64, Box<dyn Error>> {
        let now = now_ms / 1000;
        if now_ms < self.plan.observation_time_ms || now >= self.valid_until {
            return Err("IOC proposal expired or clock regressed".into());
        }
        Ok(now)
    }

    pub(super) fn check_market(
        &self,
        snapshot: &Snapshot,
        now_ms: u64,
    ) -> Result<(), Box<dyn Error>> {
        if snapshot.product != self.original.product {
            return Err("IOC product rules changed".into());
        }
        let p = snapshot.plan_offline(
            now_ms,
            self.policy,
            self.budget,
            self.plan.slippage_bps,
            &self.plan.hard_ceiling_usd,
        )?;
        // A ceiling can hide a moved ask. Compare the observed prices too,
        // so even a movement preserving the selected limit needs new review.
        if p.bid_usd != self.plan.bid_usd
            || p.ask_usd != self.plan.ask_usd
            || p.limit_ticks != self.plan.limit_ticks
            || p.quantity_lots != self.plan.quantity_lots
            || p.modeled_total_reserve_cents != self.plan.modeled_total_reserve_cents
        {
            return Err("IOC market or economics changed; no repricing".into());
        }
        Ok(())
    }
}
