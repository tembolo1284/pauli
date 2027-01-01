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

    fn clean(&self, expected: Probe, obs: &Observation<'_>) -> Result<(), IntentError> {
        let product = self.product().product_id();
        let r = obs.reply();
        if obs.probe() != &expected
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
        Ok(())
    }

    pub fn diagnose(&self, scope: &str, obs: &Observation<'_>) -> Result<Pattern, IntentError> {
        self.clean(self.probe(scope)?, obs)?;
        let r = obs.reply();
        let product = self.product().product_id();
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

impl MarketBuy {
    /// Test one explicit rate against an otherwise inconclusive preview.
    /// Some is a hypothetical debit for the intended principal, never a wire size.
    pub fn test_inclusive_fee(
        &self,
        scope: &str,
        obs: &Observation<'_>,
        bps: u32,
    ) -> Result<Option<D>, IntentError> {
        if self.diagnose(scope, obs)? != Pattern::Inconclusive
            || bps == 0
            || u64::from(bps) > crate::budget::FEE_BUFFER_BPS
        {
            return Ok(None);
        }
        let r = obs.reply();
        let target = usd_cents(self.principal_cents())?;
        let q = amount(&r.quote_size)?;
        let fee = amount(&r.commission_total)?;
        let places = r
            .quote_size
            .as_deref()
            .and_then(|s| s.split_once('.'))
            .map(|(_, f)| f.trim_end_matches('0').len());
        if places != Some(15)
            || amount(&r.order_total)? != target
            || !q.compare(target)?.is_lt()
            || q.checked_add(fee)? != q.with_buffer(bps)?
        {
            return Ok(None);
        }

        // Hypothesis only. Both gross and target / (1 + rate) must round
        // to this quote. Compare exact endpoints and refuse midpoint ties.
        let half = D::parse("0.0000000000000005")?;
        let lo = q.checked_sub(half)?;
        let hi = q.checked_add(half)?;
        let gross = amount(&r.base_size)?.checked_mul(amount(&r.est_average_filled_price)?)?;
        if lo.compare(gross)?.is_lt()
            && hi.compare(gross)?.is_gt()
            && lo.with_buffer(bps)?.compare(target)?.is_lt()
            && hi.with_buffer(bps)?.compare(target)?.is_gt()
        {
            return Ok(Some(target.with_buffer(bps)?));
        }
        Ok(None)
    }
}

/// The distinction concerns estimated base times price only.
#[derive(Debug, PartialEq, Eq)]
pub enum AdjustedEstimate {
    Exact,
    RoundedAt15Places,
}

impl MarketBuy {
    pub fn adjusted_probe(&self, scope: &str, wire_cents: u64) -> Result<Probe, IntentError> {
        self.check_adjusted_quote(wire_cents)?;
        Probe::adjusted(
            self.product().product_id(),
            self.principal_cents(),
            wire_cents,
            scope,
        )
        .map_err(|_| failure("unsupported adjusted market preview"))
    }

    /// Strict money fields. Neither outcome verifies a fill or authorizes a trade.
    pub fn diagnose_adjusted(
        &self,
        scope: &str,
        wire_cents: u64,
        obs: &Observation<'_>,
    ) -> Result<AdjustedEstimate, IntentError> {
        self.clean(self.adjusted_probe(scope, wire_cents)?, obs)?;
        let r = obs.reply();
        let q = amount(&r.quote_size)?;
        let fee = amount(&r.commission_total)?;
        let debit = amount(&r.order_total)?;
        if debit != usd_cents(wire_cents)? || fee.is_zero() {
            return Err(failure("adjusted preview debit or fee mismatch"));
        }
        self.check_cost(
            self.product().product_id(),
            "USD",
            &q.to_string(),
            &fee.to_string(),
            &debit.to_string(),
        )?;
        let gross = amount(&r.base_size)?.checked_mul(amount(&r.est_average_filled_price)?)?;
        let half = D::parse("0.0000000000000005")?;
        if gross == q {
            Ok(AdjustedEstimate::Exact)
        } else if q.checked_sub(half)?.compare(gross)?.is_lt()
            && q.checked_add(half)?.compare(gross)?.is_gt()
        {
            Ok(AdjustedEstimate::RoundedAt15Places)
        } else {
            Err(failure(
                "adjusted preview gross inconsistent with principal",
            ))
        }
    }
}
