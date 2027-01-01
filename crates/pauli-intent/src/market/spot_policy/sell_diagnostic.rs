//! Estimate diagnostics only. No approval, settlement or submission.
use super::{
    InventoryObservation, SpotPlanning,
    sell_sizing::{SellSizing, SellStyle},
};
use crate::{IntentError, budget::FEE_BUFFER_BPS, decimal::ExactDecimal as D, failure};
use pauli_coinbase::{
    authenticated::sized_sell::{Observation, Probe},
    snapshots::ObservedProduct,
};
use pauli_core::{PriceTicks, Quantity};

pub struct SellDiagnostic {
    sizing: SellSizing,
    probe: Probe,
    min: D,
    max: D,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Relation {
    TotalPlusFeeEqualsGross,
    TotalEqualsGross,
    Inconclusive,
}

#[derive(Debug)]
pub struct Estimate {
    pub fixture: bool,
    pub base: D,
    pub average: D,
    pub gross: D,
    pub quote: D,
    pub fee: D,
    pub total: D,
    pub relation: Relation,
}

impl Estimate {
    /// Arithmetic hypothesis only. This does not verify fee currency.
    pub fn estimated_net(&self) -> Option<D> {
        (self.relation == Relation::TotalPlusFeeEqualsGross).then_some(self.total)
    }
}

impl SpotPlanning<'_> {
    /// Size a fresh ten-dollar gross target. Never take a mutable sizing
    /// report or an arbitrary JSON body as input.
    pub fn sell_diagnostic(
        &self,
        r: &ObservedProduct,
        i: &InventoryObservation,
        style: SellStyle,
        scope: &str,
    ) -> Result<SellDiagnostic, IntentError> {
        let sizing = self.size_sell(r, i, "10.00", style)?;
        let qty = Quantity::new(sizing.lots).map_err(|_| failure("invalid sell lots"))?;
        let limit = match sizing.limit_usd {
            None => None,
            Some(price) => {
                let ticks = crate::market::exact_price_ticks(
                    &price.to_string(),
                    self.contract.instrument(),
                )?;
                Some(PriceTicks::new(ticks).map_err(|_| failure("invalid sell ticks"))?)
            }
        };
        let probe = Probe::new(r, qty, limit, scope).map_err(|_| failure("invalid sell probe"))?;
        Ok(SellDiagnostic {
            sizing,
            probe,
            min: self.contract.minimum_quote(),
            max: D::parse(&r.quote_max_size)?,
        })
    }
}

impl SellDiagnostic {
    pub fn sizing(&self) -> &SellSizing {
        &self.sizing
    }
    pub fn probe(&self) -> &Probe {
        &self.probe
    }

    pub fn inspect(&self, o: &Observation<'_>) -> Result<Estimate, IntentError> {
        let r = o
            .reply_for(&self.probe)
            .ok_or_else(|| failure("different sell preview"))?;
        if !r.errs.is_empty()
            || !r.warning.is_empty()
            || r.is_max
            || r.product_id
                .as_deref()
                .is_some_and(|p| p != self.sizing.product.product_id())
            || r.side.as_deref().is_some_and(|s| s != "SELL")
            || !(1..=128).contains(&r.preview_id.len())
            || !r.preview_id.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err(failure("unclean sell response"));
        }
        let number = |s: &Option<String>| {
            D::parse(s.as_deref().ok_or_else(|| failure("missing sell amount"))?)
        };
        let base = number(&r.base_size)?;
        let average = number(&r.est_average_filled_price)?;
        let gross = base.checked_mul(average)?;
        let quote = number(&r.quote_size)?;
        let fee = number(&r.commission_total)?;
        let total = number(&r.order_total)?;
        if base != self.sizing.base
            || self.sizing.limit_usd.is_some_and(|p| p != average)
            || gross.compare(self.min)?.is_lt()
            || gross.compare(self.max)?.is_gt()
            || quote.is_zero()
            || total.is_zero()
            || gross
                .checked_add(fee)?
                .compare(gross.with_buffer(FEE_BUFFER_BPS as u32)?)?
                .is_gt()
        {
            return Err(failure(
                "sell size, price, amount or fee outside diagnostic bounds",
            ));
        }
        let relation = if quote != gross || fee.is_zero() {
            Relation::Inconclusive
        } else if total.checked_add(fee)? == gross {
            Relation::TotalPlusFeeEqualsGross
        } else if total == gross {
            Relation::TotalEqualsGross
        } else {
            Relation::Inconclusive
        };
        Ok(Estimate {
            fixture: o.is_fixture(),
            base,
            average,
            gross,
            quote,
            fee,
            total,
            relation,
        })
    }
}
