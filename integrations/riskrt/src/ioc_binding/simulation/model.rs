//! Deterministic fictional depth and exact modeled settlement.
use super::{Result, Scenario};
use crate::ioc_binding::IocProposal;
use pauli_core::execution::{ExecutionId, Fill};
use pauli_core::lifecycle::OrderEvent;
use pauli_core::replay::{RecordAction, ReplayRecord};
use pauli_core::{PriceTicks, Quantity};
use pauli_intent::decimal::ExactDecimal as D;
use serde_json::{Value, json};

pub(super) fn model(p: &IocProposal, scenario: Scenario) -> Result<(Value, Vec<ReplayRecord>)> {
    let plan = p.plan();
    let order = p.intent.order();
    let spec = p.intent.instrument();
    let n = plan.quantity_lots;
    let limit = plan.limit_ticks;
    let ask = limit.checked_sub(plan.advance_ticks).ok_or("bad ask")?;
    let above = limit.checked_add(1).ok_or("price overflow")?;
    let levels = match scenario {
        Scenario::Full if n > 1 && ask < limit => vec![(ask, n / 2), (limit, n - n / 2)],
        Scenario::Full => vec![(ask, n)],
        Scenario::Partial if n > 1 => vec![(ask, n / 2), (above, n)],
        Scenario::Partial => return Err("partial fixture needs at least two lots".into()),
        Scenario::Zero => vec![(above, n)],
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
    for &(ticks, available) in &levels {
        if ticks > limit || left == 0 {
            continue;
        }
        let lots = left.min(available);
        let value = D::from_units(lots, spec.quantity_increment())?
            .checked_mul(D::from_units(ticks, spec.price_increment())?)?;
        let fee = value.checked_mul(D::parse("0.005")?)?;
        gross = gross.checked_add(value)?;
        fees = fees.checked_add(fee)?;
        left -= lots;
        let id = ExecutionId::new(format!("fictional-fill-{}", fills.len() + 1))?;
        fills.push(json!({
            "execution_id": id.as_str(), "quantity_lots": lots,
            "price_ticks": ticks, "gross_usd": value.to_string(),
            "commission_usd": fee.to_string()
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
        actions.push(event(OrderEvent::CancelConfirmed));
        "CANCELLED"
    };
    let debit = gross.checked_add(fees)?;
    let cents = |n: u64| D::parse(&format!("{}.{:02}", n / 100, n % 100));
    if gross.compare(D::parse(&plan.limit_notional_usd)?)?.is_gt()
        || debit
            .compare(cents(plan.modeled_total_reserve_cents)?)?
            .is_gt()
        || debit.compare(cents(plan.modeled_budget_cents)?)?.is_gt()
        || debit
            .compare(gross.with_buffer(plan.fee_buffer_bps as u32)?)?
            .is_gt()
    {
        return Err("simulated debit exceeds approved economics".into());
    }
    let records = actions
        .into_iter()
        .enumerate()
        .map(|(i, action)| ReplayRecord::new(i as u64 + 1, action))
        .collect();
    Ok((
        json!({
            "arrival_asks_ticks_lots": levels,
            "terminal_status": terminal, "requested_lots": n,
            "filled_lots": n - left, "canceled_lots": left,
            "unique_fills": fills.len(), "fills": fills,
            "gross_usd": gross.to_string(), "commission_usd": fees.to_string(),
            "debit_usd": debit.to_string(), "fixture_fee_bps": 50,
        }),
        records,
    ))
}
