//! Single BTC market-buy rehearsal in an isolated paper directory.
//! No trading authority, riskrt ledger updates, or order transport.
pub mod bound;
use crate::{SubmitError, account_lock::PortfolioLease, failure, hash_value, write_new};
use pauli_intent::{
    context::BalanceEvidence,
    decimal::ExactDecimal as D,
    ioc_preview::POLICY,
    market::{
        ioc::Snapshot,
        spot_policy::{
            SpotPlanning,
            market_buy::{QuoteRules, check_funding},
        },
    },
    spot_contract::{SpotContract, SpotProduct::Btc},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fs, io::Read, path::Path};

pub const SCOPE: &str = "11111111-1111-4111-8111-111111111111";
const WIRE: u64 = 4036;
const HOLD: u64 = 4040;
type R<T> = Result<T, SubmitError>;
fn err(e: impl std::fmt::Display) -> SubmitError {
    failure(e.to_string())
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sample {
    pub snapshot: Snapshot,
    pub quote_step: String,
    pub quote_max: String,
    pub base_max: String,
    pub auction: bool,
    pub view_only: bool,
    pub wallet: String,
    pub balances: Vec<BalanceEvidence>,
    pub wallet_ms: u64,
    pub preview_ms: u64,
    pub reviewed_ms: u64,
    pub fixture: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Receipt {
    pub binding: String,
    pub held_cents: u64,
    pub consumed: bool,
}

impl Sample {
    fn review(&self) -> R<String> {
        self.checked(|_, o| Ok(o.reply().preview_id.clone()))
    }
    pub fn paper_request(&self, id: pauli_core::ClientOrderId) -> R<crate::btc_market::Request> {
        self.checked(|plan, o| crate::btc_market::Request::checked(plan, SCOPE, o, id))
    }
    fn checked<T>(
        &self,
        finish: impl FnOnce(
            &pauli_intent::market::spot_policy::market_buy::MarketBuy,
            &pauli_coinbase::authenticated::market_buy::Observation<'_>,
        ) -> R<T>,
    ) -> R<T> {
        let now = self.reviewed_ms;
        let b = &self.snapshot.book;
        if self.wallet != "paper-usd"
            || self.balances.len() != 1
            || self.wallet_ms == 0
            || self.wallet_ms > b.requested_at_ms
            || b.requested_at_ms > b.received_at_ms
            || b.received_at_ms > self.preview_ms
            || self.preview_ms > now
            || now - self.wallet_ms > POLICY.max_quote_age_ms
        {
            return Err(failure("invalid paper wallet or clock sequence"));
        }
        let c = SpotContract::from_public(Btc, &self.snapshot.product).map_err(err)?;
        let p = SpotPlanning::new(&c, &self.snapshot, now, POLICY)
            .map_err(err)?
            .market_buy(
                "40.00",
                QuoteRules {
                    product: Btc,
                    quote_increment: &self.quote_step,
                    quote_max_size: &self.quote_max,
                    view_only: self.view_only,
                    auction_mode: self.auction,
                },
            )
            .map_err(err)?;
        let cash = check_funding(std::slice::from_ref(&p), SCOPE, &self.balances).map_err(err)?;
        if cash != HOLD {
            return Err(failure("unexpected modeled USD requirement"));
        }
        let probe = p.adjusted_probe(SCOPE, WIRE).map_err(err)?;
        let obs = probe.fixture(self.fixture.as_bytes()).map_err(err)?;
        p.diagnose_adjusted(SCOPE, WIRE, &obs).map_err(err)?;
        let r = obs.reply();
        let n = |v: &Option<String>| D::parse(v.as_deref().unwrap_or("")).map_err(err);
        let avg = n(&r.est_average_filled_price)?;
        let size = n(&r.base_size)?;
        let ask = D::parse(&b.ask_price).map_err(err)?;
        let depth = D::parse(&b.ask_size).map_err(err)?;
        let inside = |x: D, lo: D, hi: D| -> R<bool> {
            Ok(!x.compare(lo).map_err(err)?.is_lt() && !x.compare(hi).map_err(err)?.is_gt())
        };
        let minimum = D::from_units(
            c.instrument().minimum_quantity().lots(),
            c.instrument().quantity_increment(),
        )
        .map_err(err)?;
        if !inside(size, minimum, D::parse(&self.base_max).map_err(err)?)?
            || !inside(avg, D::parse(&b.bid_price).map_err(err)?, ask)?
            || size.compare(depth).map_err(err)?.is_gt()
            || ask
                .checked_mul(depth)
                .map_err(err)?
                .compare(D::parse("40").map_err(err)?)
                .map_err(err)?
                .is_lt()
        {
            return Err(failure(
                "paper estimate outside size, spread or depth bounds",
            ));
        }
        finish(&p, &obs)
    }

    fn terms(&self) -> Value {
        json!({"portfolio":SCOPE,"side":"BUY","style":"market_market_ioc",
            "principal_cents":4000,"quote_cents":WIRE,"reserve_cents":HOLD,
            "wallet":self.wallet,"cash":self.balances,"product":self.snapshot.product,
            "quote_step":self.quote_step,"quote_max":self.quote_max,
            "base_max":self.base_max,"ask":self.snapshot.book.ask_price})
    }
    fn record(&self, prior: Option<&Sample>) -> R<Value> {
        let id = self.review()?;
        let parent = if let Some(old) = prior {
            let b = &self.snapshot.book;
            if self.terms() != old.terms()
                || id == old.review()?
                || self.wallet_ms <= old.reviewed_ms
                || b.venue_time_ms <= old.snapshot.book.venue_time_ms
                || self.reviewed_ms - old.reviewed_ms >= POLICY.max_quote_age_ms
            {
                return Err(failure(
                    "changed terms, repeated evidence or expired rehearsal",
                ));
            }
            Some(hash_value(&old.record(None)?)?)
        } else {
            None
        };
        Ok(
            json!({"schema":"pauli.paper-btc-market.v1","terms":self.terms(),
            "mode":"OfflineOnly","parent":parent,"sample":self,"held_cents":HOLD,
            "trading_authorized":false,"riskrt_approved":false,"submission_requests":0}),
        )
    }
}

fn load(path: &Path, prior: Option<&Sample>) -> R<Sample> {
    if !path.symlink_metadata().map_err(err)?.is_file() {
        return Err(failure("invalid rehearsal file"));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(err)?
        .take((crate::MAX_FILE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    if bytes.len() > crate::MAX_FILE_BYTES {
        return Err(failure("oversized rehearsal"));
    }
    let v: Value = serde_json::from_slice(&bytes).map_err(err)?;
    let s: Sample = serde_json::from_value(v["sample"].clone()).map_err(err)?;
    let body = s.record(prior)?;
    let expected = envelope(body)?;
    if bytes != serde_json::to_vec_pretty(&expected).map_err(err)? {
        return Err(failure("changed rehearsal evidence"));
    }
    Ok(s)
}
fn envelope(mut record: Value) -> R<Value> {
    let digest = hash_value(&record)?;
    record["sha256"] = json!(digest);
    Ok(record)
}

const FIRST: &str = "btc-paper-hold.json";
const SECOND: &str = "btc-paper-use.json";

fn state(root: &Path) -> R<(Sample, Receipt)> {
    let old = load(&root.join(FIRST), None)?;
    let used = root.join(SECOND);
    let consumed = match used.symlink_metadata() {
        Ok(_) => {
            load(&used, Some(&old))?;
            true
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(err(e)),
    };
    let binding = hash_value(&old.record(None)?)?;
    Ok((
        old,
        Receipt {
            binding,
            held_cents: HOLD,
            consumed,
        },
    ))
}

pub fn reserve(root: &Path, s: &Sample) -> R<Receipt> {
    let _lease = PortfolioLease::acquire(root, SCOPE)?;
    if !matches!(root.join(SECOND).symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
    {
        return Err(failure("existing use evidence"));
    }
    write_new(&root.join(FIRST), &envelope(s.record(None)?)?)?;
    Ok(state(root)?.1)
}
pub fn consume(root: &Path, binding: &str, fresh: &Sample) -> R<Receipt> {
    let _lease = PortfolioLease::acquire(root, SCOPE)?;
    let (old, r) = state(root)?;
    if r.consumed || binding != r.binding {
        return Err(failure("used or mismatched paper hold"));
    }
    write_new(&root.join(SECOND), &envelope(fresh.record(Some(&old))?)?)?;
    Ok(state(root)?.1)
}
pub fn recover(root: &Path) -> R<Receipt> {
    let _lease = PortfolioLease::acquire(root, SCOPE)?;
    Ok(state(root)?.1)
}
