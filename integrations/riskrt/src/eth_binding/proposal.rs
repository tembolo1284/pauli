//! Reconstructible ETH fixture intent; no prepared order or transport access.
use super::{ETH_FIXTURE_PORTFOLIO, Result};
use pauli_core::{ClientOrderId, NewOrder, OrderKind, PriceTicks, Quantity, Side, TimeInForce};
use pauli_intent::{
    budget::OfflineBudget,
    decimal::ExactDecimal as D,
    identity::ExecutionIdentity,
    intent::OrderIntent,
    market::{
        MarketPolicy,
        ioc::Snapshot,
        sell::{InventoryObservation, SellControls, SellPolicy},
        spot_policy::SpotPlanning,
    },
    spot_contract::{SpotContract, SpotProduct},
};
use riskrt_crypto::approval::MAX_APPROVAL_LIFETIME_SECONDS;
use riskrt_pauli::durable::eth_fixture::normalize_eth_fixture;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// Four independently selected offline limit policies.
#[derive(Debug, Clone)]
pub enum Controls {
    PassiveBuy {
        budget: OfflineBudget,
        offset_bps: u32,
        ceiling: String,
    },
    IocBuy {
        budget: OfflineBudget,
        slippage_bps: u16,
        ceiling: String,
    },
    Sell {
        size: String,
        floor: String,
        policy: SellPolicy,
    },
}

pub struct Inputs<'a> {
    pub logical_id: &'a str,
    pub leg_id: &'a str,
    pub now_ms: u64,
    pub valid_until: u64,
    pub market_policy: MarketPolicy,
    pub controls: Controls,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Economics {
    pub side: Side,
    pub post_only: bool,
    pub ticks: u64,
    pub lots: u64,
    pub notional: u128,
    pub cash: u128,
    pub settled: u64,
    pub available: u64,
}

#[derive(Debug, Clone)]
pub(super) struct ReviewBinding {
    pub diagnostic: String,
    pub risk_inputs: String,
}

#[derive(Debug)]
pub struct Proposal {
    pub(super) intent: OrderIntent,
    pub(super) approval_id: ClientOrderId,
    pub(super) valid_until: u64,
    pub(super) original: Snapshot,
    pub(super) inventory: InventoryObservation,
    pub(super) observed: u64,
    pub(super) economics: Economics,
    contract: SpotContract,
    controls: Controls,
    market_policy: MarketPolicy,
    plan: Value,
    pub(super) review: Option<ReviewBinding>,
}

impl Proposal {
    pub fn build(
        contract: &SpotContract,
        market: &Snapshot,
        inventory: &InventoryObservation,
        input: Inputs<'_>,
    ) -> Result<Self> {
        Self::build_inner(contract, market, inventory, input, None)
    }

    pub(super) fn build_inner(
        contract: &SpotContract,
        market: &Snapshot,
        inventory: &InventoryObservation,
        input: Inputs<'_>,
        review: Option<ReviewBinding>,
    ) -> Result<Self> {
        let now = input.now_ms / 1000;
        let ttl = input
            .valid_until
            .checked_sub(now)
            .ok_or("invalid ETH deadline")?;
        if ttl == 0 || ttl > MAX_APPROVAL_LIFETIME_SECONDS {
            return Err("invalid ETH fixture lifetime".into());
        }
        let logical = ClientOrderId::new(input.logical_id)?;
        let leg = ClientOrderId::new(input.leg_id)?;
        let (economics, plan) = planned(
            contract,
            market,
            inventory,
            input.now_ms,
            input.market_policy,
            &input.controls,
        )?;
        // A retry with changed economics retains both logical IDs, but the
        // fingerprint changes. The durable registry cannot grant it twice.
        let key = json!([ETH_FIXTURE_PORTFOLIO, logical.as_str(), leg.as_str()]);
        let id = |domain: &str| -> Result<ClientOrderId> {
            Ok(ClientOrderId::new(format!(
                "{:x}",
                Sha256::digest(serde_json::to_vec(&json!([domain, key]))?)
            ))?)
        };
        let order_id = id("pauli.eth-fixture-order.v1")?;
        let approval_id = id("pauli.eth-fixture-approval.v1")?;
        let mut binding = json!({
            "schema": "pauli.eth-fixture-binding.v1",
            "logical_key": key, "order_id": order_id.as_str(), "approval_id": approval_id.as_str(),
            "valid_until": input.valid_until, "market": market, "inventory": inventory, "plan": plan,
            "market_policy": [input.market_policy.max_quote_age_ms, input.market_policy.max_round_trip_ms,
                input.market_policy.max_future_skew_ms, u64::from(input.market_policy.max_spread_basis_points)],
        });
        if let Some(r) = &review {
            binding["preview_review"] = json!({
                "diagnostic_sha256": r.diagnostic, "risk_inputs_sha256": r.risk_inputs,
            });
        }
        let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&binding)?));
        let identity = ExecutionIdentity::new(&digest, leg.as_str(), ETH_FIXTURE_PORTFOLIO)?;
        let spec = contract.instrument().clone();
        let order = NewOrder::new(
            order_id,
            spec.id().clone(),
            economics.side,
            Quantity::new(economics.lots)?,
            OrderKind::Limit {
                price: PriceTicks::new(economics.ticks)?,
            },
            if economics.post_only {
                TimeInForce::GoodTillCancelled
            } else {
                TimeInForce::ImmediateOrCancel
            },
        );
        let intent = OrderIntent::new(identity, order, spec, economics.post_only)?;
        normalize_eth_fixture(&intent)?;
        Ok(Self {
            intent,
            approval_id,
            valid_until: input.valid_until,
            original: market.clone(),
            inventory: inventory.clone(),
            observed: input.now_ms,
            economics,
            contract: contract.clone(),
            controls: input.controls,
            market_policy: input.market_policy,
            plan,
            review,
        })
    }

    pub fn plan(&self) -> &Value {
        &self.plan
    }
    pub fn binding_id(&self) -> &str {
        self.intent.identity().proposal_id().as_str()
    }
    pub fn fingerprint(&self) -> String {
        self.intent.fingerprint().to_string()
    }
    pub(super) fn clock(&self, now_ms: u64) -> Result<u64> {
        if now_ms < self.observed || now_ms / 1000 >= self.valid_until {
            return Err("ETH fixture clock regressed or proposal expired".into());
        }
        Ok(now_ms / 1000)
    }

    pub(super) fn revalidate(
        &self,
        market: &Snapshot,
        inventory: &InventoryObservation,
        now_ms: u64,
    ) -> Result<()> {
        let (economics, _) = planned(
            &self.contract,
            market,
            inventory,
            now_ms,
            self.market_policy,
            &self.controls,
        )?;
        let a = &self.original.book;
        let b = &market.book;
        if market.product != self.original.product
            || (&a.bid_price, &a.ask_price, &a.bid_size, &a.ask_size)
                != (&b.bid_price, &b.ask_price, &b.bid_size, &b.ask_size)
            || inventory.settled_base != self.inventory.settled_base
            || inventory.available_base != self.inventory.available_base
            || economics != self.economics
        {
            return Err("ETH market or inventory changed; new review required".into());
        }
        Ok(())
    }
}

fn planned(
    contract: &SpotContract,
    market: &Snapshot,
    inventory: &InventoryObservation,
    now_ms: u64,
    policy: MarketPolicy,
    controls: &Controls,
) -> Result<(Economics, Value)> {
    if contract.product() != SpotProduct::Eth
        || inventory.product_id != "ETH-USD"
        || inventory.base_currency != "ETH"
        || !inventory.complete_and_idle
        || now_ms
            .checked_sub(inventory.observed_at_ms)
            .is_none_or(|age| age > policy.max_quote_age_ms)
    {
        return Err("complete fresh ETH inventory and contract required".into());
    }
    let planning = SpotPlanning::new(contract, market, now_ms, policy)?;
    let lot = contract.instrument().quantity_increment();
    let tick = contract.instrument().price_increment();
    let settled = D::parse(&inventory.settled_base)?;
    let available = D::parse(&inventory.available_base)?;
    if available.compare(settled)?.is_gt() {
        return Err("available exceeds settled inventory".into());
    }
    let whole = settled.floor_units(lot)?;
    let settled_lots = whole
        .checked_add(u64::from(settled != D::from_units(whole, lot)?))
        .ok_or("settled lots overflow")?;
    let available_lots = available.floor_units(lot)?;
    // Use only typed outputs of the existing exact spot planners.
    let (side, post_only, ticks, lots, cash, buy_notional, plan) = match controls {
        Controls::PassiveBuy {
            budget,
            offset_bps,
            ceiling,
        } => {
            let p = planning.passive_buy(*budget, *offset_bps, ceiling)?;
            let price = D::parse(&p.limit_usd)?;
            let ticks = price.floor_units(tick)?;
            if price != D::from_units(ticks, tick)? {
                return Err("passive price grid mismatch".into());
            }
            (
                Side::Buy,
                true,
                ticks,
                p.quantity_lots,
                u128::from(p.modeled_total_reserve_cents),
                Some(u128::from(p.rounded_notional_cents)),
                serde_json::to_value(p)?,
            )
        }
        Controls::IocBuy {
            budget,
            slippage_bps,
            ceiling,
        } => {
            let p = planning.ioc_buy(*budget, *slippage_bps, ceiling)?;
            (
                Side::Buy,
                false,
                p.limit_ticks,
                p.quantity_lots,
                u128::from(p.modeled_total_reserve_cents),
                Some(u128::from(p.rounded_notional_cents)),
                serde_json::to_value(p)?,
            )
        }
        Controls::Sell {
            size,
            floor,
            policy,
        } => {
            let p = planning.sell(
                inventory,
                SellControls {
                    base_size: size,
                    hard_floor_usd: floor,
                    order_policy: *policy,
                },
            )?;
            (
                Side::Sell,
                matches!(policy, SellPolicy::Passive { .. }),
                p.limit_ticks,
                p.quantity_lots,
                0,
                None,
                serde_json::to_value(p)?,
            )
        }
    };
    // ETH fixture is pinned independently by the risk adapter. General
    // checked conversion here never assumes the BTC grid.
    let cents = [lots, ticks, lot.atoms(), tick.atoms()]
        .into_iter()
        .try_fold(100_u128, |n, x| n.checked_mul(u128::from(x)))
        .ok_or("notional overflow")?
        .div_ceil(10_u128.pow(lot.scale() + tick.scale()));
    if buy_notional.is_some_and(|n| n != cents) {
        return Err("planner notional disagreement".into());
    }
    Ok((
        Economics {
            side,
            post_only,
            ticks,
            lots,
            notional: cents,
            cash,
            settled: settled_lots,
            available: available_lots,
        },
        plan,
    ))
}
