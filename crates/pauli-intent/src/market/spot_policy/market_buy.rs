//! Offline market buys. Principal excludes fees and has no wire-size interpretation.
use super::SpotPlanning;
use crate::budget::{FEE_BUFFER_BPS, MAX_OFFLINE_BUDGET_CENTS, parse_usd_cents, usd_cents};
use crate::context::BalanceEvidence;
use crate::decimal::ExactDecimal as D;
use crate::spot_contract::SpotProduct;
use crate::{IntentError, failure};

/// Additional product fields, separate from price ticks and base lots.
#[derive(Clone, Copy)]
pub struct QuoteRules<'a> {
    pub product: SpotProduct,
    pub quote_increment: &'a str,
    pub quote_max_size: &'a str,
    pub view_only: bool,
    pub auction_mode: bool,
}

/// Construction requires a checked book. No payload, order ID or live approval.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarketBuy {
    product: SpotProduct,
    principal: u64,
    fee: u64,
    step: pauli_core::instrument::DecimalIncrement,
    max_quote: D,
}

impl SpotPlanning<'_> {
    pub fn market_buy(&self, usd: &str, q: QuoteRules<'_>) -> Result<MarketBuy, IntentError> {
        self.require_ioc()?;
        if !matches!(q.product, SpotProduct::Btc | SpotProduct::Eth)
            || q.product != self.contract.product()
            || q.view_only
            || q.auction_mode
        {
            return Err(failure("ineligible market buy"));
        }
        if usd.len() > 64 {
            return Err(failure("oversized USD input"));
        }
        let cents = parse_usd_cents(usd)?;
        if !(100..=MAX_OFFLINE_BUDGET_CENTS).contains(&cents) {
            return Err(failure("market principal outside offline bounds"));
        }
        let amount = usd_cents(cents)?;
        let step = pauli_coinbase::parse_increment(q.quote_increment)
            .map_err(|_| failure("invalid quote increment"))?;
        let max_quote = D::parse(q.quote_max_size)?;
        if !on_grid(cents, step)
            || amount.compare(self.contract.minimum_quote())?.is_lt()
            || amount.compare(max_quote)?.is_gt()
        {
            return Err(failure("principal violates quote units or bounds"));
        }
        Ok(MarketBuy {
            product: q.product,
            principal: cents,
            step,
            max_quote,
            fee: (cents * FEE_BUFFER_BPS).div_ceil(10_000),
        })
    }
}

fn on_grid(cents: u64, step: pauli_core::instrument::DecimalIncrement) -> bool {
    // Even u64::MAX times 10^18 fits in u128.
    let units = u128::from(cents) * 10_u128.pow(step.scale());
    units % (100 * u128::from(step.atoms())) == 0
}

impl MarketBuy {
    pub(crate) fn check_adjusted_quote(&self, wire: u64) -> Result<(), IntentError> {
        if wire <= self.principal
            || wire > self.modeled_debit_cents()
            || !on_grid(wire, self.step)
            || usd_cents(wire)?.compare(self.max_quote)?.is_gt()
        {
            return Err(failure("adjusted quote outside product or funding bounds"));
        }
        Ok(())
    }

    pub fn product(&self) -> SpotProduct {
        self.product
    }
    pub fn principal_cents(&self) -> u64 {
        self.principal
    }
    pub fn modeled_fee_cents(&self) -> u64 {
        self.fee
    }
    pub fn modeled_debit_cents(&self) -> u64 {
        self.principal + self.fee
    }

    /// Requires independently identified purchase, fee and full debit.
    /// Passing this arithmetic check establishes no venue provenance.
    pub fn check_cost(
        &self,
        product_id: &str,
        currency: &str,
        purchase: &str,
        commission: &str,
        debit: &str,
    ) -> Result<(), IntentError> {
        let gross = usd_cents(self.principal)?;
        let total = D::parse(debit)?;
        if product_id != self.product.product_id()
            || currency != "USD"
            || D::parse(purchase)? != gross
            || gross.checked_add(D::parse(commission)?)? != total
            || total
                .compare(gross.with_buffer(FEE_BUFFER_BPS as u32)?)?
                .is_gt()
        {
            return Err(failure("market buy cost mismatch or excessive fee"));
        }
        Ok(())
    }
}

/// One USD balance covers the sum of independently rounded debits.
/// A successful estimate neither reserves cash nor authorizes a second order.
pub fn check_funding(
    plans: &[MarketBuy],
    portfolio: &str,
    balances: &[BalanceEvidence],
) -> Result<u64, IntentError> {
    let mut usd = balances.iter().filter(|a| a.currency == "USD");
    let cash = usd.next().ok_or_else(|| failure("missing USD wallet"))?;
    if plans.is_empty()
        || !crate::identity::valid_uuid(portfolio)
        || cash.portfolio_id != portfolio
        || usd.next().is_some()
        || !D::parse(&cash.held)?.is_zero()
    {
        return Err(failure("invalid plan scope or encumbered USD wallet"));
    }
    let sum = plans.iter().try_fold(0_u64, |s, p| {
        s.checked_add(p.modeled_debit_cents())
            .ok_or_else(|| failure("cash sum overflow"))
    })?;
    if D::parse(&cash.available)?.compare(usd_cents(sum)?)?.is_lt() {
        return Err(failure("insufficient available USD including fees"));
    }
    Ok(sum)
}
