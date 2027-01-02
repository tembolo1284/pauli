//! Paired Pauli and riskrt checks for one offline BTC market trial.
//! The journal is authoritative within one intact, private trial directory.
#[cfg(unix)]
pub mod cash;
use super::*;
use pauli_coinbase::authenticated::market_buy::Reply;
use riskrt_crypto::approval::{
    ApprovalRequest,
    btc_quote::{self, Quote, Review},
};
use sha2::{Digest, Sha256};

#[derive(Debug, PartialEq, Eq)]
pub struct PaperReceipt {
    pub approval_id: String,
    pub client_order_id: String,
    pub expires_ms: u64,
    pub journal: Receipt,
}

fn cents(text: &str) -> Result<u64> {
    let d = D::parse(text)?;
    let step = parse_increment("0.01")?;
    let n = d.floor_units(step)?;
    if !d.compare(D::from_units(n, step)?)?.is_eq() {
        return Err("fractional cent in paper quote".into());
    }
    Ok(n)
}

fn terms(obs: &Observation<'_>) -> Result<Quote> {
    let r: Reply = serde_json::from_str(&obs.sample.fixture)?;
    let book = &obs.sample.snapshot.book;
    Ok(Quote {
        principal_cents: cents(r.quote_size.as_deref().ok_or("missing principal")?)?,
        fee_cents: cents(r.commission_total.as_deref().ok_or("missing commission")?)?,
        quote_cents: cents(r.order_total.as_deref().ok_or("missing debit")?)?,
        bid_ticks: cents(&book.bid_price)?,
        ask_ticks: cents(&book.ask_price)?,
        preview_id: r.preview_id,
    })
}

fn identity(first: &Observation<'_>, until: u64) -> Result<ApprovalRequest> {
    let input = serde_json::to_vec(&("pauli.paper-btc-quote.v1", first.sample, &first.risk))?;
    let digest = |tag: &str| {
        format!(
            "{:x}",
            Sha256::new()
                .chain_update(tag.as_bytes())
                .chain_update([0])
                .chain_update(&input)
                .finalize()
        )
    };
    Ok(ApprovalRequest {
        approval_id: digest("approval"),
        client_order_id: digest("client"),
        proposal_id: digest("proposal"),
        leg_id: "paper-btc-usd-buy".into(),
        fingerprint: digest("evidence"),
        requested_expires_at: until.min(first.sample.reviewed_ms / 1000 + 6),
    })
}

fn bind(obs: &mut Observation<'_>, id: &ApprovalRequest, review: Review, used: bool) -> Result<()> {
    let risk = &mut obs.risk;
    if review.held_cents != u128::from(obs.sample.paper_amounts()?.1)
        || risk["stress_lots"] != review.stress_lots
        || risk["stress_cents"] != review.stress_cents.to_string()
        || risk["projected_gross_cents"] != review.projected_gross_cents.to_string()
    {
        return Err("Pauli and riskrt paper scenarios disagree".into());
    }
    risk["paper_quote"] = json!({
        "schema":"pauli.paper-btc-quote.v1","consumed":used,
        "approval_id":id.approval_id,"client_order_id":id.client_order_id,
        "proposal_id":id.proposal_id,"leg_id":id.leg_id,"fingerprint":id.fingerprint,
        "requested_expires_at":id.requested_expires_at,"expires_ms":review.expires_ms,
        "ledger_reservation":false,"trading_authorized":false
    });
    Ok(())
}

struct Prepared<'a> {
    initial: Observation<'a>,
    fresh: Option<Observation<'a>>,
    id: ApprovalRequest,
    expires_ms: u64,
}

fn prepare<'a>(
    first: &'a Frame,
    next: Option<&'a Frame>,
    expected: Option<&str>,
) -> Result<Prepared<'a>> {
    let (mut initial, until) = first.assess()?;
    let id = identity(&initial, until)?;
    if expected.is_some_and(|value| value != id.approval_id) {
        return Err("wrong paper approval".into());
    }
    let mut approval = btc_quote::approve(
        &first.policy,
        &first.snapshot,
        &id,
        terms(&initial)?,
        first.sample.reviewed_ms,
    )?;
    let review = approval.review();
    bind(&mut initial, &id, review, false)?;
    let fresh = if let Some(f) = next {
        let (mut obs, _) = f.assess()?;
        let checked = approval.consume(
            &f.policy,
            &f.snapshot,
            &id,
            &terms(&obs)?,
            f.sample.reviewed_ms,
        )?;
        bind(&mut obs, &id, checked, true)?;
        Some(obs)
    } else {
        None
    };
    Ok(Prepared {
        initial,
        fresh,
        id,
        expires_ms: review.expires_ms,
    })
}

fn apply(
    root: &Path,
    first: &Frame,
    next: Option<&Frame>,
    expected: Option<&str>,
    step: Step,
) -> Result<PaperReceipt> {
    let Prepared {
        initial,
        fresh,
        id,
        expires_ms,
    } = prepare(first, next, expected)?;
    let journal = bound::apply(root, initial, fresh, step)?;
    Ok(PaperReceipt {
        approval_id: id.approval_id,
        client_order_id: id.client_order_id,
        expires_ms,
        journal,
    })
}

pub fn reserve(root: &Path, first: &Frame) -> Result<PaperReceipt> {
    apply(root, first, None, None, Step::Reserve)
}
pub fn consume(
    root: &Path,
    first: &Frame,
    fresh: &Frame,
    approval_id: &str,
) -> Result<PaperReceipt> {
    apply(root, first, Some(fresh), Some(approval_id), Step::Consume)
}
/// Reproduce historical reviews from both original frames, without issuing a new hold.
pub fn recover(root: &Path, first: &Frame, fresh: Option<&Frame>) -> Result<PaperReceipt> {
    apply(root, first, fresh, None, Step::Recover)
}
