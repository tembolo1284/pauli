//! BTC quote-sized paper rehearsal. The quote module adds a paper decision only.
pub mod quote;
use pauli_coinbase::parse_increment;
use pauli_intent::{budget::FEE_BUFFER_BPS, decimal::ExactDecimal as D};
use pauli_submit::market_drill::{
    Receipt, SCOPE, Sample,
    bound::{self, Observation, Step},
};
use riskrt_crypto::{Asset::Btc, Policy, Snapshot, Units, marked_exposure, summarize_portfolio};
use serde_json::{Value, json};
use std::{error::Error, path::Path};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
#[derive(Clone)]
pub struct Frame {
    pub sample: Sample,
    pub policy: Policy,
    pub snapshot: Snapshot,
}

impl Frame {
    fn assess(&self) -> Result<(Observation<'_>, u64)> {
        let (s, p, x) = (&self.sample, &self.policy, &self.snapshot);
        let (quote, hold) = s.paper_amounts()?;
        let now = s.reviewed_ms / 1000;
        let start = summarize_portfolio(p, x, now)?;
        if !start.policy_enabled
            || start.has_limit_breach()
            || p.portfolio_id != SCOPE
            || u64::from(p.fee_buffer_bps) != FEE_BUFFER_BPS
            || x.observed_at == 0
            || x.observed_at != s.wallet_ms / 1000
            || x.assets
                .values()
                .any(|a| a.mark_observed_at != x.observed_at)
        {
            return Err("disabled, breached, misaligned or wrong portfolio".into());
        }
        let cents = parse_increment("0.01")?;
        let cash = D::parse(&s.balances[0].available)?.floor_units(cents)?;
        if u128::from(cash) != x.available_usd_cents || cash < hold {
            return Err("risk snapshot and USD wallet disagree".into());
        }
        let limits = p.products.get(&Btc).ok_or("BTC missing")?;
        let btc = x.assets[&Btc];
        let product = &s.snapshot.product;
        let units = Units {
            quantity_atoms: 1,
            quantity_scale: 8,
            price_atoms: 1,
            price_scale: 2,
        };
        if limits.units != units
            || parse_increment(&product.base_increment)? != parse_increment("0.00000001")?
            || parse_increment(&product.price_increment)? != cents
        {
            return Err("BTC units changed".into());
        }
        let book = &s.snapshot.book;
        let mark = u128::from(btc.mark_ticks);
        let band = u128::from(p.max_price_deviation_bps);
        for price in [&book.bid_price, &book.ask_price] {
            let ticks = u128::from(D::parse(price)?.floor_units(cents)?);
            if ticks.abs_diff(mark) * 10000 > mark * band {
                return Err("book outside reference collar".into());
            }
        }
        // Stress the entire quote at the lower edge, then mark the enlarged
        // position at the upper edge. Neither price is an execution limit.
        let low = mark * (10000 - band) / 10000;
        if low == 0 {
            return Err("no positive stress price".into());
        }
        let high = u64::try_from((mark * (10000 + band)).div_ceil(10000))?;
        let lots = u64::try_from((u128::from(quote) * 100_000_000).div_ceil(low))?;
        let mut order = btc;
        order.mark_ticks = high;
        order.available_lots = 0;
        order.position_lots = lots;
        let notional = marked_exposure(Btc, &order)?.marked_position_cents;
        if lots > limits.max_order_lots
            || notional > limits.max_order_cents
            || lots > D::parse(&s.base_max)?.floor_units(parse_increment("0.00000001")?)?
        {
            return Err("stressed quantity or notional exceeds limits".into());
        }
        let mut after = x.clone();
        order.position_lots = btc
            .position_lots
            .checked_add(lots)
            .ok_or("position overflow")?;
        order.available_lots = btc.available_lots;
        after.assets.insert(Btc, order);
        after.available_usd_cents -= u128::from(hold);
        let end = summarize_portfolio(p, &after, now)?;
        if end.has_limit_breach() {
            return Err("projected position or gross breach".into());
        }
        let rows:Vec<Value>=p.products.iter().map(|(asset,l)|{
            let a=x.assets[asset];
            let u=l.units;
            json!({"product":asset.product(),"units":[u.quantity_atoms,u.quantity_scale,u.price_atoms,u.price_scale],
                "order_lots":l.max_order_lots,"order_cents":l.max_order_cents.to_string(),
                "position_cents":l.max_position_cents.to_string(),"lots":a.position_lots,
                "available":a.available_lots,"mark":a.mark_ticks,"mark_at":a.mark_observed_at})
        }).collect();
        let risk = json!({"policy":p.version,"enabled":p.enabled,"portfolio":p.portfolio_id,
            "age":p.max_age_seconds,"band_bps":p.max_price_deviation_bps,"fee_bps":p.fee_buffer_bps,
            "gross_limit":p.max_gross_position_cents.to_string(),"snapshot":x.version,
            "observed":x.observed_at,"idle":x.complete_and_idle,"usd_cents":cash,"assets":rows,
            "valid_until":start.valid_until,"stress_lots":lots,"stress_cents":notional.to_string(),
            "projected_gross_cents":end.gross_marked_cents().to_string(),
            "unbounded_market_price":true});
        Ok((Observation { sample: s, risk }, start.valid_until))
    }
}

fn apply(root: &Path, first: &Frame, next: Option<&Frame>, step: Step) -> Result<Receipt> {
    let (initial, until) = first.assess()?;
    let fresh = if let Some(f) = next {
        let (review, _) = f.assess()?;
        let x = &f.snapshot;
        let old = &first.snapshot;
        if f.policy != first.policy
            || x.version <= old.version
            || x.observed_at <= first.sample.reviewed_ms / 1000
            || f.sample.reviewed_ms / 1000 >= until
            || old.assets.iter().any(|(id, a)| {
                let b = x.assets[id];
                (a.position_lots, a.available_lots) != (b.position_lots, b.available_lots)
            })
        {
            return Err("expired review, stale snapshot or changed policy or inventory".into());
        }
        Some(review)
    } else {
        None
    };
    Ok(bound::apply(root, initial, fresh, step)?)
}

pub fn reserve(root: &Path, initial: &Frame) -> Result<Receipt> {
    apply(root, initial, None, Step::Reserve)
}
pub fn consume(root: &Path, initial: &Frame, fresh: &Frame) -> Result<Receipt> {
    apply(root, initial, Some(fresh), Step::Consume)
}
pub fn recover(root: &Path, initial: &Frame, fresh: Option<&Frame>) -> Result<Receipt> {
    apply(root, initial, fresh, Step::Recover)
}

#[cfg(unix)]
pub mod dispatch;
