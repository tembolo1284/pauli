//! Pure fictional liquidity, using the approved ETH grid and exact decimals.
use super::{Proposal, Result, Scenario};
use pauli_core::{
    PriceTicks, Quantity, Side,
    execution::{ExecutionId, Fill},
    lifecycle::OrderEvent,
    replay::{RecordAction, ReplayRecord},
};
use pauli_intent::{budget::FEE_BUFFER_BPS, decimal::ExactDecimal as D};
use serde_json::{Value, json};

#[derive(Debug)]
pub(super) struct Settlement {
    pub value: Value,
    pub records: Vec<ReplayRecord>,
}

fn cents(n: u128) -> Result<D> {
    Ok(D::parse(&format!("{}.{:02}", n / 100, n % 100))?)
}

pub(super) fn model(p: &Proposal, scenario: Scenario) -> Result<Settlement> {
    let e = &p.economics;
    let order = p.intent.order();
    let spec = p.intent.instrument();
    let lot = spec.quantity_increment();
    let tick = spec.price_increment();
    let n = e.lots;
    let limit = e.ticks;
    let buy = e.side == Side::Buy;
    let ioc = !e.post_only;
    let book = &p.original.book;
    let best = if ioc {
        D::parse(if buy {
            &book.ask_price
        } else {
            &book.bid_price
        })?
        .floor_units(tick)?
    } else {
        limit
    };
    let eligible = |price: u64| price > 0 && if buy { price <= limit } else { price >= limit };
    if !eligible(best) {
        return Err("fictional arrival price violates ETH limit".into());
    }
    // These are scenario-generated quantities, not the retained public book's
    // available liquidity. Passive fills represent later fictional takers.
    let levels = match scenario {
        Scenario::Full if n > 1 => vec![(best, n / 2), (limit, n - n / 2)],
        Scenario::Full => vec![(best, n)],
        Scenario::Partial if n > 1 => vec![(best, n / 2)],
        Scenario::Partial => return Err("partial fixture needs at least two lots".into()),
        Scenario::Zero => vec![],
    };
    let event = |event| RecordAction::Event {
        client_order_id: order.client_order_id().clone(),
        event,
    };
    let mut actions = vec![
        RecordAction::Register(order.clone()),
        event(OrderEvent::SubmissionStarted),
        event(OrderEvent::Acknowledged),
    ];
    let zero = D::parse("0")?;
    let fee_rate = D::parse("0.005")?;
    let mut gross = zero;
    let mut fees = zero;
    let mut left = n;
    let mut fills = Vec::new();
    for &(ticks, lots) in &levels {
        if lots == 0 || lots > left || !eligible(ticks) {
            return Err("fictional ETH fill violates approved economics".into());
        }
        let value = D::from_units(lots, lot)?.checked_mul(D::from_units(ticks, tick)?)?;
        let fee = value.checked_mul(fee_rate)?;
        gross = gross.checked_add(value)?;
        fees = fees.checked_add(fee)?;
        left -= lots;
        let id = ExecutionId::new(format!("fictional-eth-fill-{}", fills.len() + 1))?;
        fills.push(json!({
            "execution_id": id.as_str(), "quantity_lots": lots,
            "price_ticks": ticks, "gross_usd": value.to_string(),
            "commission_usd": fee.to_string(),
        }));
        actions.push(event(OrderEvent::Execution(Fill::new(
            order.client_order_id().clone(),
            id,
            Quantity::new(lots)?,
            PriceTicks::new(ticks)?,
        ))));
    }
    let terminal = if left == 0 {
        "FILLED"
    } else {
        if !ioc {
            actions.push(event(OrderEvent::CancelRequested));
        }
        actions.push(event(OrderEvent::CancelConfirmed));
        "CANCELLED"
    };
    let filled = D::from_units(n - left, lot)?;
    let canceled = D::from_units(left, lot)?;
    let requested = D::from_units(n, lot)?;
    let limit_value = filled.checked_mul(D::from_units(limit, tick)?)?;
    let max_fee = gross
        .with_buffer(FEE_BUFFER_BPS as u32)?
        .checked_sub(gross)?;
    if fees.compare(max_fee)?.is_gt()
        || (buy && gross.compare(limit_value)?.is_gt())
        || (!buy && gross.compare(limit_value)?.is_lt())
        || filled.checked_add(canceled)? != requested
    {
        return Err("ETH price, fee or quantity conservation failed".into());
    }

    let debit = if buy { gross.checked_add(fees)? } else { zero };
    let credit = if buy { zero } else { gross.checked_sub(fees)? };
    let reserved = cents(e.cash)?;
    // Cash reserve is riskrt's conservatively rounded amount; the residual
    // includes price improvement and unused commission allowance.
    let returned_cash = reserved.checked_sub(debit)?;
    let initial_settled = D::parse(&p.inventory.settled_base)?;
    let initial_available = D::parse(&p.inventory.available_base)?;
    let held_base = if buy { zero } else { requested };
    let returned_base = if buy { zero } else { canceled };
    let free_while_held = initial_available.checked_sub(held_base)?;
    let final_settled = if buy {
        initial_settled.checked_add(filled)?
    } else {
        initial_settled.checked_sub(filled)?
    };
    let final_available = if buy {
        initial_available.checked_add(filled)?
    } else {
        free_while_held.checked_add(returned_base)?
    };
    if reserved != debit.checked_add(returned_cash)?
        || (!buy && held_base != filled.checked_add(returned_base)?)
        || final_available.compare(final_settled)?.is_gt()
        || initial_settled.checked_sub(initial_available)?
            != final_settled.checked_sub(final_available)?
    {
        return Err("modeled ETH balance conservation failed".into());
    }

    let records = actions
        .into_iter()
        .enumerate()
        .map(|(i, action)| ReplayRecord::new(i as u64 + 1, action))
        .collect();
    Ok(Settlement {
        value: json!({
            "product_id": "ETH-USD",
            "side": if buy { "BUY" } else { "SELL" },
            "order_policy": if ioc { "marketable-limit-ioc" } else { "passive-post-only-gtc" },
            "liquidity": if ioc { "fictional-arrival-levels" } else { "fictional-later-takers" },
            "eligible_ticks_lots": levels,
            "terminal_status": terminal,
            "terminal_reason": if left == 0 { "filled" } else if ioc { "ioc-remainder" } else { "explicit-fixture-cancellation" },
            "limit_ticks": limit, "requested_lots": n, "filled_lots": n - left,
            "canceled_lots": left, "unique_fills": fills.len(), "fills": fills,
            "gross_usd": gross.to_string(), "commission_usd": fees.to_string(),
            "debit_usd": debit.to_string(), "credit_usd": credit.to_string(),
            "fixture_fee_bps": 50,
            "modeled_cash": {
                "initial_reserved_usd": reserved.to_string(),
                "execution_debit_usd": debit.to_string(),
                "execution_credit_usd": credit.to_string(),
                "remaining_hold_before_terminal_usd": returned_cash.to_string(),
                "returned_at_terminal_usd": returned_cash.to_string(),
                "terminal_hold_usd": "0",
                "cash_delta_only_not_wallet_balance": true,
            },
            "modeled_inventory": {
                "initial_settled_base": initial_settled.to_string(),
                "initial_available_base": initial_available.to_string(),
                "initial_held_base": held_base.to_string(),
                "free_base_after_reservation": free_while_held.to_string(),
                "acquired_base": if buy { filled } else { zero }.to_string(),
                "sold_base": if buy { zero } else { filled }.to_string(),
                "remaining_hold_before_terminal_base": returned_base.to_string(),
                "returned_at_terminal_base": returned_base.to_string(),
                "terminal_hold_base": "0",
                "final_settled_base": final_settled.to_string(),
                "final_available_base": final_available.to_string(),
            },
            "accounting_mode": "HypotheticalOnly",
        }),
        records,
    })
}
