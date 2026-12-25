//! Reconstructible, immutable offline passive-policy identity.

use std::error::Error;
use std::num::NonZeroU64;

use pauli_coinbase::PublicProduct;
use pauli_core::{ClientOrderId, NewOrder, OrderKind, Quantity, Side, TimeInForce};
use pauli_intent::budget::OfflineBudget;
use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::intent::OrderIntent;
use pauli_intent::market::passive::{OfflineBuyPlan, PassiveSnapshot};
use pauli_intent::market::{MarketPolicy, passive_limit};
use pauli_intent::preparation::ExecutionLimits;
use riskrt_crypto::approval::MAX_APPROVAL_LIFETIME_SECONDS;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// Identifiers are allocated by the offline caller, not by the planner.
/// Rebuilding the same proposal requires the original observation and inputs.
pub struct ProposalInputs<'a> {
    pub logical_proposal_id: &'a str,
    pub leg_id: &'a str,
    pub client_order_id: &'a str,
    pub approval_id: &'a str,
    pub portfolio_id: &'a str,
    pub observed_at_ms: u64,
    pub valid_until: u64,
    pub market_policy: MarketPolicy,
    pub budget: OfflineBudget,
    pub offset_bps: u32,
    pub hard_ceiling_usd: &'a str,
}

/// No Deserialize or mutable fields: all economics come from the typed planner.
#[derive(Debug)]
pub struct OfflinePolicyProposal {
    pub(super) intent: OrderIntent,
    pub(super) approval_id: ClientOrderId,
    pub(super) plan: OfflineBuyPlan,
    pub(super) valid_until: u64,
    pub(super) limits: ExecutionLimits,
    pub(super) original: PassiveSnapshot,
    pub(super) policy: MarketPolicy,
    pub(super) budget: OfflineBudget,
}

fn product_identity(p: &PublicProduct) -> Value {
    json!({
        "product_id": p.product_id,
        "product_type": p.product_type,
        "base_currency_id": p.base_currency_id,
        "quote_currency_id": p.quote_currency_id,
        "base_increment": p.base_increment,
        "price_increment": p.price_increment,
        "base_min_size": p.base_min_size,
        "quote_min_size": p.quote_min_size,
        "status": p.status,
        "trading_disabled": p.trading_disabled,
        "is_disabled": p.is_disabled,
        "cancel_only": p.cancel_only,
        "limit_only": p.limit_only,
        "post_only": p.post_only,
    })
}

impl OfflinePolicyProposal {
    pub fn build(
        original: &PassiveSnapshot,
        inputs: ProposalInputs<'_>,
    ) -> Result<Self, Box<dyn Error>> {
        let now = inputs.observed_at_ms / 1000;
        let ttl = inputs
            .valid_until
            .checked_sub(now)
            .ok_or("proposal deadline precedes observation")?;
        if ttl == 0 || ttl > MAX_APPROVAL_LIFETIME_SECONDS {
            return Err("invalid offline proposal lifetime".into());
        }

        let logical_id = ClientOrderId::new(inputs.logical_proposal_id)?;
        let client_id = ClientOrderId::new(inputs.client_order_id)?;
        let approval_id = ClientOrderId::new(inputs.approval_id)?;
        let policy = inputs.market_policy;
        let plan = original.plan_buy(
            inputs.observed_at_ms,
            policy,
            inputs.budget,
            inputs.offset_bps,
            inputs.hard_ceiling_usd,
        )?;
        let spec = original.product.instrument_spec()?;
        let price = passive_limit(
            &spec,
            &original.book,
            Side::Buy,
            plan.offset_ticks,
            inputs.observed_at_ms,
            policy,
        )?;
        let quantity = Quantity::new(plan.quantity_lots)?;

        // The full 64-character digest fits both existing identity validators.
        // Domain separation is inside the hashed document, not a truncated prefix.
        // All numbers here are integers; JSON object keys have deterministic
        // ordering under the locked serde_json configuration.
        let binding = json!({
            "schema": "pauli.offline-passive-policy-binding.v1",
            "logical_proposal_id": logical_id.as_str(),
            "leg_id": inputs.leg_id,
            "client_order_id": client_id.as_str(),
            "approval_id": approval_id.as_str(),
            "portfolio_id": inputs.portfolio_id,
            "valid_until": inputs.valid_until,
            "plan": plan,
            "product": product_identity(&original.product),
            "book": {
                "product_id": original.book.product_id,
                "requested_at_ms": original.book.requested_at_ms,
                "venue_time_ms": original.book.venue_time_ms,
                "received_at_ms": original.book.received_at_ms,
                "bid_price": original.book.bid_price,
                "ask_price": original.book.ask_price,
                "bid_size": original.book.bid_size,
                "ask_size": original.book.ask_size,
            },
            "market_policy": {
                "max_quote_age_ms": policy.max_quote_age_ms,
                "max_round_trip_ms": policy.max_round_trip_ms,
                "max_future_skew_ms": policy.max_future_skew_ms,
                "max_spread_basis_points": policy.max_spread_basis_points,
            },
        });
        let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&binding)?));
        let identity = ExecutionIdentity::new(&digest, inputs.leg_id, inputs.portfolio_id)?;
        let order = NewOrder::new(
            client_id,
            spec.id().clone(),
            Side::Buy,
            quantity,
            OrderKind::Limit { price },
            TimeInForce::GoodTillCancelled,
        );
        let intent = OrderIntent::new(identity, order, spec, true)?;
        let limits = ExecutionLimits::new(
            NonZeroU64::new(plan.quantity_lots).ok_or("zero quantity")?,
            NonZeroU64::new(plan.modeled_budget_cents).ok_or("zero budget")?,
            2,
        )?;
        Ok(Self {
            intent,
            approval_id,
            plan,
            valid_until: inputs.valid_until,
            limits,
            original: original.clone(),
            policy,
            budget: inputs.budget,
        })
    }

    pub fn plan(&self) -> &OfflineBuyPlan {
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
            return Err("offline proposal is expired or clock regressed".into());
        }
        Ok(now)
    }

    pub(super) fn check_market(
        &self,
        snapshot: &PassiveSnapshot,
        now_ms: u64,
    ) -> Result<(), Box<dyn Error>> {
        if product_identity(&snapshot.product) != product_identity(&self.original.product) {
            return Err("product rules changed; new proposal required".into());
        }
        let proposed = snapshot.plan_buy(
            now_ms,
            self.policy,
            self.budget,
            self.plan.offset_bps,
            &self.plan.hard_ceiling_usd,
        )?;
        if proposed.limit_usd != self.plan.limit_usd
            || proposed.quantity_lots != self.plan.quantity_lots
            || proposed.modeled_total_reserve_cents != self.plan.modeled_total_reserve_cents
        {
            return Err("market changed selected price or economics; new proposal required".into());
        }
        Ok(())
    }
}
