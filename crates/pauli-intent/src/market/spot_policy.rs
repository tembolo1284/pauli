//! Product-scoped offline planning with a retained public spot contract.
//!
//! Deliberately separate from the BTC-only pilot and preview APIs. The
//! immutable observation borrows the independently selected contract,
//! so no market report can silently choose another asset or grid.

use super::{
    MarketPolicy,
    ioc::{Snapshot, select_buy_with_spec},
    ioc_policy::{MAX_SLIPPAGE_BPS, OfflineIocBuyPlan},
    passive::{OfflineBuyPlan, PassiveSnapshot},
    sell::{InventoryObservation, OfflineSellPlan, SellControls, SellPolicy},
};
use crate::budget::OfflineBudget;
use crate::spot_contract::{SpotContract, SpotProduct};
use crate::{IntentError, failure};

/// Explicit offline order-policy allowlist, independent of recognition
/// and of both public product observation and live execution eligibility.
pub const fn offline_policy_enabled(product: SpotProduct) -> bool {
    matches!(product, SpotProduct::Btc | SpotProduct::Eth)
}

/// A caller-supplied/replay observation, not a capability to execute.
/// There is no conversion to intent, approval, reservation or payload.
pub struct SpotPlanning<'a> {
    contract: &'a SpotContract,
    snapshot: &'a Snapshot,
    now_ms: u64,
    policy: MarketPolicy,
}

impl<'a> SpotPlanning<'a> {
    /// Compare the full economic contract against the fresh snapshot,
    /// then check book identity, timestamps, spread and exact units.
    /// The clock is the supplied observation time, not a live clock.
    pub fn new(
        contract: &'a SpotContract,
        snapshot: &'a Snapshot,
        now_ms: u64,
        policy: MarketPolicy,
    ) -> Result<Self, IntentError> {
        if !offline_policy_enabled(contract.product()) {
            return Err(failure("product not onboarded for offline spot policies"));
        }
        contract.verify_unchanged(&snapshot.product)?;
        contract.book_units(&snapshot.book, now_ms, policy)?;
        Ok(Self {
            contract,
            snapshot,
            now_ms,
            policy,
        })
    }

    pub fn passive_buy(
        &self,
        budget: OfflineBudget,
        offset_bps: u32,
        ceiling_usd: &str,
    ) -> Result<OfflineBuyPlan, IntentError> {
        let passive = PassiveSnapshot {
            product: self.snapshot.product.clone(),
            book: self.snapshot.book.clone(),
        };
        passive.plan_buy_with_spec(
            self.contract.instrument().clone(),
            self.now_ms,
            self.policy,
            budget,
            offset_bps,
            ceiling_usd,
        )
    }

    pub fn ioc_buy(
        &self,
        budget: OfflineBudget,
        slippage_bps: u16,
        ceiling_usd: &str,
    ) -> Result<OfflineIocBuyPlan, IntentError> {
        self.require_ioc()?;
        if slippage_bps > MAX_SLIPPAGE_BPS {
            return Err(failure("offline IOC slippage must be between 0 and 50 bps"));
        }
        let selection = select_buy_with_spec(
            self.snapshot,
            self.contract.instrument().clone(),
            self.now_ms,
            self.policy,
            slippage_bps,
            ceiling_usd,
        )?;
        self.snapshot
            .offline_from_selection(self.now_ms, budget, slippage_bps, selection)
    }

    pub fn sell(
        &self,
        inventory: &InventoryObservation,
        controls: SellControls<'_>,
    ) -> Result<OfflineSellPlan, IntentError> {
        if matches!(controls.order_policy, SellPolicy::Ioc { .. }) {
            self.require_ioc()?;
        }
        self.snapshot.plan_sell_with_spec(
            self.contract.instrument().clone(),
            inventory,
            self.now_ms,
            self.policy,
            controls,
        )
    }

    fn require_ioc(&self) -> Result<(), IntentError> {
        if !self.contract.ioc_compatible() {
            return Err(failure("public product flags prohibit selected IOC policy"));
        }
        Ok(())
    }
}

pub mod market_buy;
pub mod sell_diagnostic;
pub mod sell_sizing;
