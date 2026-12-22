//! Nonnegative inputs, signed residuals, 18 decimal places.
use super::Result;

const SCALE: i128 = 1_000_000_000_000_000_000;

pub fn atoms(s: &str) -> Result<i128> {
    let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
    if whole.is_empty()
        || s.len() > 64
        || s.ends_with('.')
        || frac.len() > 18
        || !whole
            .bytes()
            .chain(frac.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Err("invalid wallet decimal".into());
    }
    let tail = format!("{frac:0<18}").parse::<i128>()?;
    whole
        .parse::<i128>()?
        .checked_mul(SCALE)
        .and_then(|v| v.checked_add(tail))
        .ok_or_else(|| "wallet amount overflow".into())
}

pub fn show(n: i128) -> String {
    let sign = if n < 0 { "-" } else { "" };
    let magnitude = n.unsigned_abs();
    let scale = SCALE as u128;
    format!("{sign}{}.{:018}", magnitude / scale, magnitude % scale)
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

pub fn movement(before: i128, after: i128, expected: i128) -> Result<serde_json::Value> {
    let actual = after.checked_sub(before).ok_or("delta overflow")?;
    let gap = actual.checked_sub(expected).ok_or("residual overflow")?;
    Ok(serde_json::json!({
        "expected":show(expected), "observed":show(actual),
        "unexplained":show(gap), "matches":gap==0
    }))
}
