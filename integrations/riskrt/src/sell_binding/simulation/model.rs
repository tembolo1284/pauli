//! Fictional fills and cancellation; exact modeled inventory and cash credit.
use super::{Result, Scenario};
use crate::sell_binding::SellProposal;
use pauli_core::execution::{ExecutionId, Fill};
use pauli_core::lifecycle::OrderEvent;
use pauli_core::replay::{RecordAction, ReplayRecord};
use pauli_core::{PriceTicks, Quantity};
use pauli_intent::decimal::ExactDecimal as D;
use serde_json::{Value, json};

pub(super) fn model(p: &SellProposal, scenario: Scenario) -> Result<(Value, Vec<ReplayRecord>)> {
    let plan = p.plan();
    let order = p.intent.order();
    let spec = p.intent.instrument();
    let n = plan.quantity_lots;
    let limit = plan.limit_ticks;
    let lot = spec.quantity_increment();
    let tick = spec.price_increment();
    let ioc = plan.order_policy == "marketable-limit-ioc";
    let bid = D::parse(&plan.bid_usd)?.floor_units(tick)?;
    // Passive executions occur only against fictional later takers, at the
    // resting limit. They do not cross the original book on admission.
    let best = if ioc { bid } else { limit };
    if best < limit || (ioc && limit > bid) {
        return Err("invalid modeled sell price".into());
    }
    // No eligible liquidity for the unfilled IOC remainder. No implicit
    // expiry for passive GTC: its remainder requires explicit cancellation.
    let levels = match scenario {
        Scenario::Full if n > 1 => vec![(best, n / 2), (limit, n - n / 2)],
        Scenario::Full => vec![(best, n)],
        Scenario::Partial if n > 1 => vec![(best, n / 2)],
        Scenario::Partial => return Err("partial fixture needs at least two lots".into()),
        Scenario::Zero => vec![],
    };
    let mut actions = vec![RecordAction::Register(order.clone())];
    let event = |event| RecordAction::Event {
        client_order_id: order.client_order_id().clone(),
        event,
    };
    actions.push(event(OrderEvent::SubmissionStarted));
    actions.push(event(OrderEvent::Acknowledged));
    let mut left = n;
    let mut fills = Vec::new();
    let mut gross = D::parse("0")?;
    let mut fees = gross;
    let mut net = gross;
    for &(ticks, lots) in &levels {
        if lots == 0 || lots > left || ticks < limit || ticks > best {
            return Err("invalid fictional sell fill".into());
        }
        let value = D::from_units(lots, lot)?.checked_mul(D::from_units(ticks, tick)?)?;
        let fee = value.checked_mul(D::parse("0.005")?)?;
        let proceeds = value.checked_sub(fee)?;
        gross = gross.checked_add(value)?;
        fees = fees.checked_add(fee)?;
        net = net.checked_add(proceeds)?;
        left -= lots;
        let id = ExecutionId::new(format!("fictional-sell-fill-{}", fills.len() + 1))?;
        fills.push(json!({
            "execution_id": id.as_str(), "quantity_lots": lots,
            "price_ticks": ticks, "gross_usd": value.to_string(),
            "commission_usd": fee.to_string(), "net_usd": proceeds.to_string()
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
    let min_net = D::from_units(n - left, lot)?
        .checked_mul(D::from_units(limit, tick)?)?
        .checked_mul(D::parse(&format!(
            "0.{:04}",
            10_000 - plan.modeled_fee_bps
        ))?)?;
    if gross != fees.checked_add(net)?
        || net.compare(min_net)?.is_lt()
        || fees
            .compare(gross.checked_mul(D::parse(&format!("0.{:04}", plan.modeled_fee_bps))?)?)?
            .is_gt()
    {
        return Err("simulated proceeds breach approved economics".into());
    }
    let initial_available = D::parse(&plan.available_base)?;
    let initial_settled = D::parse(&plan.settled_base)?;
    let held = D::from_units(n, lot)?;
    let sold = D::from_units(n - left, lot)?;
    let released = D::from_units(left, lot)?;
    let free_while_held = initial_available.checked_sub(held)?;
    let final_available = free_while_held.checked_add(released)?;
    let final_settled = initial_settled.checked_sub(sold)?;
    if held != sold.checked_add(released)?
        || final_available != initial_available.checked_sub(sold)?
        || final_available.compare(final_settled)?.is_gt()
    {
        return Err("modeled inventory does not conserve".into());
    }
    let records = actions
        .into_iter()
        .enumerate()
        .map(|(i, action)| ReplayRecord::new(i as u64 + 1, action))
        .collect();
    Ok((
        json!({
            "liquidity": if ioc { "fictional-arrival-bids" } else { "fictional-later-takers" },
            "eligible_ticks_lots": levels,
            "terminal_status": terminal, "requested_lots": n,
            "filled_lots": n - left, "canceled_lots": left,
            "unique_fills": fills.len(), "fills": fills,
            "gross_usd": gross.to_string(), "commission_usd": fees.to_string(),
            "net_usd": net.to_string(), "fixture_fee_bps": 50,
            "modeled_inventory": {
                "initial_settled_base": initial_settled.to_string(),
                "initial_available_base": initial_available.to_string(),
                "initial_held_base": held.to_string(),
                "free_base_while_remaining_held": free_while_held.to_string(),
                "sold_base": sold.to_string(),
                "remaining_hold_before_terminal_base": released.to_string(),
                "canceled_base_returned_at_terminal": released.to_string(),
                "terminal_hold_base": "0",
                "final_settled_base": final_settled.to_string(),
                "final_available_base": final_available.to_string(),
            },
            "modeled_cash_credit_usd": net.to_string(),
            "cash_credit_only_not_wallet_balance": true,
            "accounting_mode": "HypotheticalOnly",
        }),
        records,
    ))
}
