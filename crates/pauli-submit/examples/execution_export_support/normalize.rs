//! Convert already validated source fills
//! into diagnostic export rows.

use std::collections::BTreeSet;
use std::error::Error;

use pauli_coinbase::history::HistoricalFill;

use pauli_intent::decimal::ExactDecimal;

use serde_json::Value;

use super::schema::{
    Execution,
    Scope,
    Totals,
};

const SCALE: u128 = 1_000_000_000_000_000_000;

pub fn identifier(
    value: &str,
) -> Result<(), &'static str> {
    if value.is_empty()
        || value.len() > 256
        || !value.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(
            "unsupported identifier or timestamp spelling",
        );
    }

    Ok(())
}

pub fn normalize(
    scope: &Scope,
    raw: Vec<Value>,
    limit: &str,
) -> Result<(Vec<Execution>, Totals), Box<dyn Error>> {
    let limit = ExactDecimal::parse(limit)?;

    if limit.is_zero() {
        return Err(
            "zero approved limit".into(),
        );
    }

    let mut entries = BTreeSet::new();
    let mut trades = BTreeSet::new();

    let mut rows = Vec::new();

    let (
        mut size,
        mut gross,
        mut fees,
    ) = (
        0_u128,
        0_u128,
        0_u128,
    );

    for item in raw {
        let fill: HistoricalFill =
            serde_json::from_value(item.clone())?;

        if fill.order_id != scope.venue_order_id
            || fill.product_id != scope.product_id
            || fill.side != "BUY"
            || fill.size_in_quote
            || item["retail_portfolio_id"].as_str()
                != Some(scope.portfolio_id.as_str())
            || item["trade_type"].as_str()
                != Some("FILL")
        {
            return Err(
                "foreign or unsupported fill".into(),
            );
        }

        for value in [
            &fill.entry_id,
            &fill.trade_id,
            &fill.trade_time,
        ] {
            identifier(value)?;
        }

        if !entries.insert(fill.entry_id.clone())
            || !trades.insert(fill.trade_id.clone())
        {
            return Err(
                "duplicate normalized execution identity"
                    .into(),
            );
        }

        let quantity = ExactDecimal::parse(
            &fill.size,
        )?;

        let price = ExactDecimal::parse(
            &fill.price,
        )?;

        let fee = ExactDecimal::parse(
            &fill.commission,
        )?;

        if quantity.is_zero()
            || price.is_zero()
            || price.compare(limit)?.is_gt()
        {
            return Err(
                "invalid fill quantity or price".into(),
            );
        }

        let value = quantity.checked_mul(price)?;

        size = add(
            size,
            &quantity.to_string(),
        )?;

        gross = add(
            gross,
            &value.to_string(),
        )?;

        fees = add(
            fees,
            &fee.to_string(),
        )?;

        rows.push(Execution {
            execution_id:
                scope.execution_id(&fill.entry_id)?,

            entry_id: fill.entry_id,
            trade_id: fill.trade_id,
            trade_time: fill.trade_time,

            base_size: quantity.to_string(),
            price: price.to_string(),
            gross_quote: value.to_string(),

            commission_reported: fee.to_string(),

            commission_currency: None,
        });
    }

    rows.sort_by(
        |a, b| a.entry_id.cmp(&b.entry_id),
    );

    let totals = Totals {
        execution_count: rows.len(),

        filled_base: format_atoms(size),

        gross_quote: format_atoms(gross),

        commission_reported: format_atoms(fees),
    };

    Ok((rows, totals))
}

fn add(
    current: u128,
    value: &str,
) -> Result<u128, Box<dyn Error>> {
    let decimal =
        ExactDecimal::parse(value)?.to_string();

    let (whole, fraction) = decimal
        .split_once('.')
        .unwrap_or((&decimal, ""));

    let fractional = if fraction.is_empty() {
        0
    } else {
        fraction.parse::<u128>()?
            * 10_u128.pow(
                18 - fraction.len() as u32,
            )
    };

    let atoms = whole
        .parse::<u128>()?
        .checked_mul(SCALE)
        .and_then(|n| n.checked_add(fractional))
        .ok_or("decimal amount overflow")?;

    Ok(
        current
            .checked_add(atoms)
            .ok_or("decimal sum overflow")?,
    )
}

fn format_atoms(atoms: u128) -> String {
    format!(
        "{}.{:018}",
        atoms / SCALE,
        atoms % SCALE,
    )
    .trim_end_matches('0')
    .trim_end_matches('.')
    .to_owned()
}

#[cfg(test)]
#[path = "normalize/tests.rs"]
mod tests;
