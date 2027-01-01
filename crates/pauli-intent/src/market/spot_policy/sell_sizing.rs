//! Offline sizing for independent USD gross targets. No order or reservation.
use super::{InventoryObservation, SpotPlanning};
use crate::{
    IntentError, budget::OfflineBudget, decimal::ExactDecimal as D, failure,
    market::sell::checked_inventory, spot_contract::SpotProduct,
};
use pauli_coinbase::snapshots::ObservedProduct;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SellStyle {
    PostOnlyAtAsk,
    MarketIoc,
}

#[derive(Debug, PartialEq, Eq)]
pub struct SellSizing {
    pub product: SpotProduct,
    pub style: SellStyle,
    pub target_usd: D,
    pub reference_usd: D,
    pub limit_usd: Option<D>,
    pub minimum_lots: u64,
    pub minimum_base: D,
    pub lots: u64,
    pub base: D,
    pub estimated_gross_usd: D,
    pub remaining_available_lots: u64,
}

impl SpotPlanning<'_> {
    /// Round the reference size down. Never enlarge a target or silently
    /// shrink the result to fit depth, inventory or a product maximum.
    pub fn size_sell(
        &self,
        rules: &ObservedProduct,
        inventory: &InventoryObservation,
        target: &str,
        style: SellStyle,
    ) -> Result<SellSizing, IntentError> {
        if rules.product != self.snapshot.product
            || rules.view_only
            || rules.auction_mode
            || target.len() > 64
        {
            return Err(failure("ineligible sell observation or target"));
        }
        let target_usd = OfflineBudget::from_usd(target)?.amount()?;
        let spec = self.contract.instrument();
        let step = spec.quantity_increment();
        let book = self
            .contract
            .book_units(&self.snapshot.book, self.now_ms, self.policy)?;
        let ticks = match style {
            SellStyle::PostOnlyAtAsk => book.ask_ticks,
            SellStyle::MarketIoc => {
                self.require_ioc()?;
                book.bid_ticks
            }
        };
        let reference_usd = D::from_units(ticks, spec.price_increment())?;
        let unit = D::from_units(1, step)?.checked_mul(reference_usd)?;
        let (_, quote_min_lots) = self.contract.minimum_quote().ratio_bounds(unit)?;
        let minimum_lots = spec.minimum_quantity().lots().max(quote_min_lots);
        let (lots, _) = target_usd.ratio_bounds(unit)?;
        let base = D::from_units(lots, step)?;
        let (_, inventory_base) =
            checked_inventory(inventory, &rules.product, self.now_ms, self.policy)?;
        let available = inventory_base.floor_units(step)?;
        if lots < minimum_lots
            || lots > available
            || base.compare(D::parse(&rules.base_max_size)?)?.is_gt()
            || target_usd
                .compare(D::parse(&rules.quote_max_size)?)?
                .is_gt()
        {
            return Err(failure(
                "sell outside product bounds or settled available lots",
            ));
        }
        if style == SellStyle::MarketIoc && lots > book.bid_lots {
            return Err(failure(
                "insufficient displayed bid for a single-level estimate",
            ));
        }
        Ok(SellSizing {
            product: self.contract.product(),
            style,
            target_usd,
            reference_usd,
            limit_usd: (style == SellStyle::PostOnlyAtAsk).then_some(reference_usd),
            minimum_lots,
            minimum_base: D::from_units(minimum_lots, step)?,
            lots,
            base,
            estimated_gross_usd: base.checked_mul(reference_usd)?,
            remaining_available_lots: available - lots,
        })
    }
}
