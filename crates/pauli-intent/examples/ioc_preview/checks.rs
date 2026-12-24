use super::*;

use pauli_coinbase::authenticated::ioc::IocResponse;
use pauli_intent::budget::FEE_BUFFER_BPS;
use pauli_intent::context::PreflightContext;

pub(super) fn account(c: &PreflightContext, q: &Quote, now: u64) -> Result<()> {
    for t in [
        c.permissions_observed_at,
        c.product_observed_at,
        c.balances_observed_at,
    ] {
        if (now / 1000).checked_sub(t).is_none_or(|age| age > 15) {
            return Err("stale or future snapshot".into());
        }
    }

    let [cash] = c.balances.as_slice() else {
        return Err("expected one USD account".into());
    };

    let b = &c.binding;
    let p = &c.product;

    if !b.can_view
        || b.can_trade
        || b.can_transfer
        || cash.portfolio_id != b.portfolio_id
        || b.portfolio_id != q.order.portfolio_id()
        || cash.currency != "USD"
        || p.product_id != "BTC-USD"
        || p.view_only
        || p.auction_mode
        || q.size.compare(D::parse(&p.base_max_size)?)?.is_gt()
        || q.gross.compare(D::parse(&p.quote_max_size)?)?.is_gt()
        || D::parse(&cash.available)?.compare(D::parse(USD)?)?.is_lt()
    {
        return Err("check View-only scope, product bounds and available USD".into());
    }

    Ok(())
}

// Compare the unchanged limit to the new ask and both bounds.
// Never reprice.

pub(super) fn market(s: &Snapshot, q: &Quote, now: u64, cap: &str) -> Result<()> {
    let bound = s.plan(now, POLICY, PilotBudget::from_usd(USD)?, BPS, cap)?;

    if D::parse(&s.book.ask_price)?.compare(q.limit)?.is_gt()
        || q.limit.compare(D::parse(&bound.limit_price())?)?.is_gt()
    {
        return Err("original limit outside fresh ask and collar".into());
    }

    Ok(())
}

pub(super) fn cost(q: &Quote, r: &IocResponse) -> Result<(D, D)> {
    let p = &r.preview;

    if !p.has_clean_preview() {
        return Err(format!(
            "unclean preview ({} errors, {} warnings, check preview ID)",
            p.errs.len(),
            p.warning.len()
        )
        .into());
    }

    let size = D::parse(r.base_size.as_deref().ok_or("missing preview size")?)?;

    let total = D::parse(p.order_total.as_deref().ok_or("missing preview total")?)?;

    let fee = D::parse(p.commission_total.as_deref().ok_or("missing preview fee")?)?;

    let max_total = q.gross.checked_add(fee)?;

    let modeled = q.gross.with_buffer(FEE_BUFFER_BPS.try_into()?)?;

    if size != q.size
        || total.is_zero()
        || total.compare(D::parse(USD)?)?.is_gt()
        || total.compare(max_total)?.is_gt()
        || max_total.compare(modeled)?.is_gt()
        || fee.compare(total)?.is_ge()
    {
        return Err("preview size, cash cap or fee check failed".into());
    }

    if let Some(price) = &r.est_average_filled_price {
        let price = D::parse(price)?;

        if price.is_zero() || price.compare(q.limit)?.is_gt() {
            return Err("estimated price outside IOC limit".into());
        }
    }

    Ok((total, fee))
}
