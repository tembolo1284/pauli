//! Diagnostic relationships only. No fee attestation or execution capability.
use crate::market::spot_policy::market_buy::MarketBuy;
use crate::{IntentError, budget::usd_cents, decimal::ExactDecimal as D, failure};
use pauli_coinbase::authenticated::market_buy::{Observation, Probe};

#[derive(Debug, PartialEq, Eq)]
pub enum Pattern {
    FeeAdded,
    FeeIncluded,
    Inconclusive,
}

fn amount(s: &Option<String>) -> Result<D, IntentError> {
    D::parse(
        s.as_deref()
            .ok_or_else(|| failure("missing market preview amount"))?,
    )
}

impl MarketBuy {
    pub fn probe(&self, scope: &str) -> Result<Probe, IntentError> {
        Probe::new(self.product().product_id(), self.principal_cents(), scope)
            .map_err(|_| failure("market preview outside diagnostic scope"))
    }

    pub fn diagnose(&self, scope: &str, obs: &Observation<'_>) -> Result<Pattern, IntentError> {
        let product = self.product().product_id();
        let r = obs.reply();
        if !obs.probe().matches(product, self.principal_cents(), scope)
            || r.product_id.as_deref().is_some_and(|p| p != product)
            || r.side.as_deref().is_some_and(|s| s != "BUY")
            || r.is_max
            || !r.errs.is_empty()
            || !r.warning.is_empty()
            || r.preview_id.is_empty()
            || r.preview_id.len() > 128
            || !r.preview_id.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err(failure("unclean or mismatched market preview"));
        }
        let wanted = usd_cents(self.principal_cents())?;
        let quote = amount(&r.quote_size)?;
        let gross = amount(&r.base_size)?.checked_mul(amount(&r.est_average_filled_price)?)?;
        let fee = amount(&r.commission_total)?;
        let debit = amount(&r.order_total)?;
        if gross.is_zero() || quote.is_zero() || debit.is_zero() {
            return Err(failure("empty market estimate"));
        }
        if fee.is_zero() || gross.checked_add(fee)? != debit {
            return Ok(Pattern::Inconclusive);
        }
        if gross == wanted && quote == wanted {
            self.check_cost(
                product,
                "USD",
                &gross.to_string(),
                &fee.to_string(),
                &debit.to_string(),
            )?;
            return Ok(Pattern::FeeAdded);
        }
        if debit == wanted && (quote == gross || quote == wanted) {
            return Ok(Pattern::FeeIncluded);
        }
        Ok(Pattern::Inconclusive)
    }
}
