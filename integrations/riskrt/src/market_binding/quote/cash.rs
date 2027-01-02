//! Restartable USD reservations for one offline, quote-sized BTC rehearsal.
//! Journal contents are untrusted until both Pauli and riskrt reproduce them.
use super::*;
use bound::cash::{Balance, Ledger};
use riskrt_crypto::{Asset, AssetState, ProductLimits};

#[derive(Debug, PartialEq, Eq)]
pub struct CashReceipt {
    pub approval_id: String,
    pub client_order_id: String,
    pub expires_ms: u64,
    pub balance: Balance,
}

fn number(v: &Value) -> Result<u64> {
    v.as_u64().ok_or_else(|| "expected unsigned integer".into())
}
fn text(v: &Value) -> Result<&str> {
    v.as_str().ok_or_else(|| "expected text".into())
}
fn flag(v: &Value) -> Result<bool> {
    v.as_bool().ok_or_else(|| "expected flag".into())
}

fn decode(record: &Value) -> Result<Frame> {
    let sample = serde_json::from_value(record["sample"].clone())?;
    let r = &record["portfolio_review"];
    let mut policy = Policy {
        portfolio_id: text(&r["portfolio"])?.into(),
        version: number(&r["policy"])?,
        enabled: flag(&r["enabled"])?,
        max_age_seconds: number(&r["age"])?,
        max_price_deviation_bps: number(&r["band_bps"])?.try_into()?,
        fee_buffer_bps: number(&r["fee_bps"])?.try_into()?,
        max_gross_position_cents: text(&r["gross_limit"])?.parse()?,
        products: Default::default(),
    };
    let mut snapshot = Snapshot {
        version: number(&r["snapshot"])?,
        portfolio_id: policy.portfolio_id.clone(),
        observed_at: number(&r["observed"])?,
        complete_and_idle: flag(&r["idle"])?,
        available_usd_cents: number(&r["usd_cents"])?.into(),
        assets: Default::default(),
    };
    let rows = r["assets"].as_array().ok_or("missing assets")?;
    if rows.len() > Asset::ALL.len() {
        return Err("too many assets".into());
    }
    for row in rows {
        let product = text(&row["product"])?;
        let asset = Asset::ALL
            .into_iter()
            .find(|a| a.product() == product)
            .ok_or("unknown product")?;
        let u = row["units"]
            .as_array()
            .filter(|a| a.len() == 4)
            .ok_or("invalid units")?;
        let units = Units {
            quantity_atoms: number(&u[0])?,
            quantity_scale: number(&u[1])?.try_into()?,
            price_atoms: number(&u[2])?,
            price_scale: number(&u[3])?.try_into()?,
        };
        let limits = ProductLimits {
            units,
            max_order_lots: number(&row["order_lots"])?,
            max_order_cents: text(&row["order_cents"])?.parse()?,
            max_position_cents: text(&row["position_cents"])?.parse()?,
        };
        if policy.products.insert(asset, limits).is_some() {
            return Err("duplicate product".into());
        }
        snapshot.assets.insert(
            asset,
            AssetState {
                units,
                position_lots: number(&row["lots"])?,
                available_lots: number(&row["available"])?,
                mark_ticks: number(&row["mark"])?,
                mark_observed_at: number(&row["mark_at"])?,
            },
        );
    }
    Ok(Frame {
        sample,
        policy,
        snapshot,
    })
}

fn mark(plan: &mut Prepared<'_>) {
    for o in std::iter::once(&mut plan.initial).chain(plan.fresh.iter_mut()) {
        o.risk["paper_quote"]["ledger_reservation"] = json!(true);
        o.risk["paper_quote"]["ledger_kind"] = json!("PauliPaperOnly");
    }
}
fn finish(ledger: Ledger, mut plan: Prepared<'_>, step: Step) -> Result<CashReceipt> {
    mark(&mut plan);
    let balance = ledger.apply(plan.initial, plan.fresh, step)?;
    Ok(CashReceipt {
        approval_id: plan.id.approval_id,
        client_order_id: plan.id.client_order_id,
        expires_ms: plan.expires_ms,
        balance,
    })
}

/// Only for a new paper portfolio. Reusing a slot never replaces evidence.
pub fn reserve(parent: &Path, first: &Frame) -> Result<CashReceipt> {
    let plan = prepare(first, None, None)?;
    finish(Ledger::create(parent)?, plan, Step::Reserve)
}

/// Recover at the original review times. This never extends the deadline.
pub fn recover(parent: &Path) -> Result<CashReceipt> {
    let ledger = Ledger::open(parent)?;
    let (hold, used) = ledger.inputs()?;
    let initial = decode(&hold)?;
    let fresh = used.as_ref().map(decode).transpose()?;
    let plan = prepare(&initial, fresh.as_ref(), None)?;
    finish(ledger, plan, Step::Recover)
}

/// Consume an existing reservation once. Free cash never increases on use.
pub fn consume(parent: &Path, expected: &CashReceipt, fresh: &Frame) -> Result<CashReceipt> {
    let ledger = Ledger::open(parent)?;
    let (hold, used) = ledger.inputs()?;
    if used.is_some()
        || expected.balance.journal.consumed
        || hold["sha256"] != expected.balance.journal.binding
        || expected.balance.tip != expected.balance.journal.binding
    {
        return Err("paper receipt is stale, foreign or already used".into());
    }
    let first = decode(&hold)?;
    let plan = prepare(&first, Some(fresh), Some(&expected.approval_id))?;
    let cash = u64::try_from(first.snapshot.available_usd_cents)?;
    let held = first.sample.paper_amounts()?.1;
    if expected.expires_ms != plan.expires_ms
        || expected.client_order_id != plan.id.client_order_id
        || expected.balance.opening_cents != cash
        || expected.balance.journal.held_cents != held
        || cash.checked_sub(held) != Some(expected.balance.free_cents)
    {
        return Err("paper reservation terms changed".into());
    }
    finish(ledger, plan, Step::Consume)
}

/// Compare against a tip retained outside the portfolio directory.
/// The exact expected tip must come from a previously successful call.
pub fn recover_at(parent: &Path, expected_tip: &str) -> Result<CashReceipt> {
    let state = recover(parent)?;
    if state.balance.tip != expected_tip {
        return Err("paper ledger checkpoint changed".into());
    }
    Ok(state)
}

pub use bound::cash::settlement::{Action, Fill, Outcome, Status, Terminal};
pub fn reconcile(parent: &Path, used: &str, action: Action<'_>) -> Result<Outcome> {
    let close = bound::cash::settlement::Closing::open(parent)?;
    let (hold, next) = close.inputs()?;
    let first = decode(&hold)?;
    let fresh = decode(&next)?;
    let mut plan = prepare(&first, Some(&fresh), None)?;
    mark(&mut plan);
    let second = plan.fresh.ok_or("missing second review")?;
    Ok(close.finish(plan.initial, second, used, action)?)
}
