//! One private synthetic BTC trial. Both records describe the same USD hold.
//! An interrupted pair requires inspection. Never recreate a missing record.
//! The supplied response is classified in memory only. No transport exists.
use super::*;
use pauli_coinbase::submission::SubmissionOutcome;
use pauli_core::ClientOrderId;
use pauli_submit::{
    btc_market::Request,
    transport::{HttpReply, TransportFailure},
};
use quote::cash::{self, CashReceipt};
use riskrt_crypto::ledger::{
    BtcQuoteBuy, LedgerEnvironment, LedgerScope, USD_ATOMS_PER_CENT as C,
    durable::{DurableSpotLedger as Book, LedgerGenesis},
};
use std::os::unix::fs::MetadataExt;
const FILE: &str = "btc-quote.riskl";

fn vacant(parent: &Path) -> Result<()> {
    if !matches!(parent.join("btc-paper-attempt.json").symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
    {
        return Err("prior BTC attempt or inaccessible marker".into());
    }
    Ok(())
}
fn opening(f: &Frame) -> Result<LedgerGenesis> {
    f.assess()?;
    let a = f.snapshot.assets[&Btc];
    let amount = D::parse(&f.sample.balances[0].available)?.to_string();
    let (whole, frac) = amount.split_once('.').unwrap_or((&amount, ""));
    let atoms = format!("{whole}{frac:0<18}").parse::<u128>()?;
    Ok(LedgerGenesis {
        scope: LedgerScope {
            environment: LedgerEnvironment::Paper,
            venue: "coinbase-paper".into(),
            account_id: "paper-usd".into(),
            portfolio_id: SCOPE.into(),
        },
        cash_usd_atoms: atoms,
        products: [(Btc, a.units)].into(),
        balances: [(Btc, u128::from(a.position_lots))].into(),
        history_capacity: 64,
    })
}
fn order(h: &CashReceipt, g: &LedgerGenesis) -> BtcQuoteBuy {
    BtcQuoteBuy {
        scope: g.scope.clone(),
        approval_id: h.approval_id.clone(),
        client_order_id: h.client_order_id.clone(),
        fingerprint: h.balance.journal.binding.clone(),
        principal: 4000 * C,
        fee_cap: 36 * C,
        hold: 4040 * C,
    }
}
fn verify(b: &mut Book, h: &CashReceipt, g: &LedgerGenesis) -> Result<()> {
    let v = b.view()?;
    let a = v.asset(Btc).ok_or("missing BTC")?;
    if v.reconciliation_required
        || b.last_sequence() != 2
        || v.active_order_id.as_deref() != Some(h.client_order_id.as_str())
        || v.cash_usd_atoms != g.cash_usd_atoms
        || v.held_usd_atoms != 4040 * C
        || v.risk_available_usd_cents != u128::from(h.balance.free_cents)
        || h.balance.journal.held_cents != 4040
        || a.position_atoms != g.balances[&Btc]
        || a.units != g.products[&Btc]
    {
        return Err("paper ledger and cash hold disagree".into());
    }
    // With this client already active the ledger can only replay or reject.
    b.reserve_btc_quote(order(h, g))?;
    if b.last_sequence() != 2 {
        return Err("unexpected paper journal change".into());
    }
    Ok(())
}
pub fn reserve(parent: &Path, first: &Frame) -> Result<CashReceipt> {
    vacant(parent)?;
    let g = opening(first)?;
    let h = cash::reserve(parent, first)?;
    let mut b = Book::create(parent.join(FILE), g.clone())?;
    b.reserve_btc_quote(order(&h, &g))?;
    verify(&mut b, &h, &g)?;
    Ok(h)
}
pub struct Simulation {
    pub request: Request,
    pub used: CashReceipt,
    pub outcome: SubmissionOutcome,
}
/// Both times are simulated milliseconds, bracketing the durable use.
pub fn simulate(
    parent: &Path,
    h: &CashReceipt,
    f: &Frame,
    before: u64,
    after: u64,
    reply: std::result::Result<HttpReply, TransportFailure>,
) -> Result<Simulation> {
    vacant(parent)?;
    if h.balance.journal.consumed
        || before < f.sample.reviewed_ms
        || before >= h.expires_ms
        || cash::recover_at(parent, &h.balance.tip)? != *h
    {
        return Err("stale or foreign BTC reservation".into());
    }
    let g = opening(f)?;
    let request = f
        .sample
        .paper_request(ClientOrderId::new(h.client_order_id.clone())?)?;
    if !request.is_fixture() || request.scope() != SCOPE {
        return Err("fixture required".into());
    }
    let p = parent.join(FILE);
    let m = p.symlink_metadata()?;
    if !m.is_file() || m.nlink() != 1 {
        return Err("unsafe BTC ledger".into());
    }
    let mut b = Book::recover(p, &g.scope)?;
    verify(&mut b, h, &g)?;
    let used = cash::consume(parent, h, f)?;
    if after < before
        || after >= used.expires_ms
        || !used.balance.journal.consumed
        || used.client_order_id != h.client_order_id
        || cash::recover_at(parent, &used.balance.tip)? != used
    {
        return Err("hold consumed. Reconcile without retry".into());
    }
    verify(&mut b, &used, &g)?;
    request.record_fixture(parent, &used.balance.tip, after)?;
    let outcome = request.classify(reply);
    Ok(Simulation {
        request,
        used,
        outcome,
    })
}
