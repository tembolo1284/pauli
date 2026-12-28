//! Immutable BTC sell policy and inventory binding. No executable order escapes.
use super::{Result, SELL_FIXTURE_PORTFOLIO};
use pauli_core::{ClientOrderId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce};
use pauli_intent::decimal::ExactDecimal as D;
use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::intent::OrderIntent;
use pauli_intent::market::{
    MarketPolicy,
    ioc::Snapshot,
    sell::{InventoryObservation, OfflineSellPlan, SellControls, SellPolicy},
};
use riskrt_crypto::approval::MAX_APPROVAL_LIFETIME_SECONDS;
use riskrt_pauli::durable::sell_fixture::normalize_sell_fixture;
use serde_json::json;
use sha2::{Digest, Sha256};

pub struct SellProposalInputs<'a> {
    pub logical_proposal_id: &'a str,
    pub leg_id: &'a str,
    pub observed_at_ms: u64,
    pub valid_until: u64,
    pub market_policy: MarketPolicy,
    pub controls: SellControls<'a>,
}

#[derive(Debug)]
pub struct SellProposal {
    pub(super) intent: OrderIntent,
    pub(super) approval_id: ClientOrderId,
    pub(super) plan: OfflineSellPlan,
    pub(super) original: Snapshot,
    pub(super) inventory: InventoryObservation,
    pub(super) valid_until: u64,
    pub(super) settled_lots: u64,
    pub(super) preview_digest: Option<String>,
    policy: MarketPolicy,
    order_policy: SellPolicy,
}

impl SellProposal {
    pub fn build(
        original: &Snapshot,
        inventory: &InventoryObservation,
        inputs: SellProposalInputs<'_>,
    ) -> Result<Self> {
        Self::build_inner(original, inventory, inputs, None)
    }

    pub(super) fn build_reviewed(
        original: &Snapshot,
        inventory: &InventoryObservation,
        inputs: SellProposalInputs<'_>,
        digest: &str,
        risk_digest: &str,
    ) -> Result<Self> {
        Self::build_inner(original, inventory, inputs, Some((digest, risk_digest)))
    }

    fn build_inner(
        original: &Snapshot,
        inventory: &InventoryObservation,
        inputs: SellProposalInputs<'_>,
        review: Option<(&str, &str)>,
    ) -> Result<Self> {
        let now = inputs.observed_at_ms / 1000;
        let ttl = inputs
            .valid_until
            .checked_sub(now)
            .ok_or("sell deadline precedes observation")?;
        if ttl == 0 || ttl > MAX_APPROVAL_LIFETIME_SECONDS {
            return Err("invalid sell proposal lifetime".into());
        }
        let logical = ClientOrderId::new(inputs.logical_proposal_id)?;
        let leg = ClientOrderId::new(inputs.leg_id)?;
        let policy = inputs.market_policy;
        let plan = original.plan_sell(inventory, inputs.observed_at_ms, policy, inputs.controls)?;
        let key = match review {
            Some((digest, _)) => json!([
                SELL_FIXTURE_PORTFOLIO,
                "preview-bound-v1",
                digest,
                logical.as_str(),
                leg.as_str()
            ]),
            None => json!([SELL_FIXTURE_PORTFOLIO, logical.as_str(), leg.as_str()]),
        };
        let id = |domain: &str| -> Result<ClientOrderId> {
            Ok(ClientOrderId::new(format!(
                "{:x}",
                Sha256::digest(serde_json::to_vec(&json!([domain, key]))?)
            ))?)
        };
        let order_id = id("pauli.fixture-sell-order.v1")?;
        let approval_id = id("pauli.fixture-sell-approval.v1")?;
        let mut binding = json!({
            "schema": "pauli.fixture-sell-risk-binding.v1",
            "logical_key": key, "order_id": order_id.as_str(), "approval_id": approval_id.as_str(),
            "valid_until": inputs.valid_until, "plan": plan, "market": original, "inventory": inventory,
            "market_policy": {
                "max_quote_age_ms": policy.max_quote_age_ms,
                "max_round_trip_ms": policy.max_round_trip_ms,
                "max_future_skew_ms": policy.max_future_skew_ms,
                "max_spread_basis_points": policy.max_spread_basis_points,
            },
        });
        if let Some((_, risk_digest)) = review {
            binding["reviewed_risk_evidence_sha256"] = json!(risk_digest);
        }
        let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&binding)?));
        let identity = ExecutionIdentity::new(&digest, leg.as_str(), SELL_FIXTURE_PORTFOLIO)?;
        let spec = original.product.instrument_spec()?;
        let lot = spec.quantity_increment();
        // Riskrt rounds settled exposure UP but available lots DOWN.
        let settled = D::parse(&inventory.settled_base)?;
        let whole = settled.floor_units(lot)?;
        let settled_lots = whole
            .checked_add(u64::from(settled != D::from_units(whole, lot)?))
            .ok_or("settled lots overflow")?;
        let order_policy = inputs.controls.order_policy;
        let post = matches!(order_policy, SellPolicy::Passive { .. });
        let tif = if post {
            TimeInForce::GoodTillCancelled
        } else {
            TimeInForce::ImmediateOrCancel
        };
        let order = NewOrder::new(
            order_id,
            spec.id().clone(),
            Side::Sell,
            Quantity::new(plan.quantity_lots)?,
            OrderKind::Limit {
                price: PriceTicks::new(plan.limit_ticks)?,
            },
            tif,
        );
        let intent = OrderIntent::new(identity, order, spec, post)?;
        normalize_sell_fixture(&intent)?;
        Ok(Self {
            intent,
            approval_id,
            plan,
            original: original.clone(),
            inventory: inventory.clone(),
            valid_until: inputs.valid_until,
            settled_lots,
            preview_digest: review.map(|(digest, _)| digest.into()),
            policy,
            order_policy,
        })
    }

    pub fn plan(&self) -> &OfflineSellPlan {
        &self.plan
    }
    pub fn binding_id(&self) -> &str {
        self.intent.identity().proposal_id().as_str()
    }
    pub fn fingerprint(&self) -> String {
        self.intent.fingerprint().to_string()
    }

    pub(super) fn check_clock(&self, now_ms: u64) -> Result<u64> {
        let now = now_ms / 1000;
        if now_ms < self.plan.observation_time_ms || now >= self.valid_until {
            return Err("sell proposal expired or clock regressed".into());
        }
        Ok(now)
    }

    pub(super) fn revalidate(
        &self,
        market: &Snapshot,
        inventory: &InventoryObservation,
        now_ms: u64,
    ) -> Result<()> {
        if market.product != self.original.product {
            return Err("sell product rules changed".into());
        }
        let p = market.plan_sell(
            inventory,
            now_ms,
            self.policy,
            SellControls {
                base_size: &self.plan.base_size,
                hard_floor_usd: &self.plan.hard_floor_usd,
                order_policy: self.order_policy,
            },
        )?;
        if p.bid_usd != self.plan.bid_usd
            || p.ask_usd != self.plan.ask_usd
            || p.limit_ticks != self.plan.limit_ticks
            || p.quantity_lots != self.plan.quantity_lots
            || p.settled_base != self.plan.settled_base
            || p.available_base != self.plan.available_base
            || p.modeled_net_usd != self.plan.modeled_net_usd
        {
            return Err("sell price or inventory changed; new review required".into());
        }
        Ok(())
    }
}
