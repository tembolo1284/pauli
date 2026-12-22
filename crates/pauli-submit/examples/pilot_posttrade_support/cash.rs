//! Exact quote cash diagnostics;
//! never grants permission.

use serde::Serialize;

const SCALE: u128 = 1_000_000_000_000_000_000;

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
)]
pub enum CashStatus {
    Provisional,
    NoApprovedCap,
    WithinCap,
    AboveCap,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct CashReport {
    pub status: CashStatus,

    pub approved_budget_cents: Option<u64>,

    pub recovered_value: String,
    pub recovered_commission: String,
    pub recovered_value_plus_commission: String,
}

pub fn assess(
    value: &str,
    commission: &str,
    cap: Option<u64>,
    terminal_ready: bool,
) -> Result<CashReport, &'static str> {
    let total = atoms(value)?
        .checked_add(atoms(commission)?)
        .ok_or("cash total overflow")?;

    let status = match (terminal_ready, cap) {
        (false, _) => CashStatus::Provisional,

        (true, None) => CashStatus::NoApprovedCap,

        (true, Some(cents))
            if total <= u128::from(cents) * (SCALE / 100) =>
        {
            CashStatus::WithinCap
        }

        (true, Some(_)) => CashStatus::AboveCap,
    };

    Ok(CashReport {
        status,
        approved_budget_cents: cap,

        recovered_value: format_atoms(atoms(value)?),

        recovered_commission:
            format_atoms(atoms(commission)?),

        recovered_value_plus_commission:
            format_atoms(total),
    })
}

fn atoms(
    value: &str,
) -> Result<u128, &'static str> {
    let (whole, fraction) = value
        .split_once('.')
        .unwrap_or((value, ""));

    if whole.is_empty()
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || fraction.len() > 18
        || !fraction.bytes().all(|b| b.is_ascii_digit())
        || (value.contains('.') && fraction.is_empty())
    {
        return Err("invalid unsigned decimal cash amount");
    }

    let whole = whole
        .parse::<u128>()
        .map_err(|_| "cash amount overflow")?;

    let fractional = if fraction.is_empty() {
        0
    } else {
        fraction
            .parse::<u128>()
            .map_err(|_| "invalid fractional cash")?
            * 10_u128.pow(
                18 - fraction.len() as u32,
            )
    };

    whole
        .checked_mul(SCALE)
        .and_then(|n| n.checked_add(fractional))
        .ok_or("cash amount overflow")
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
