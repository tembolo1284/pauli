//! Bounded diagnostics only. OrderPreview owns the acceptance policy.
use crate::{SubmitError, failure};
use pauli_coinbase::authenticated::OrderPreview;

fn code(value: &str) -> &str {
    match value {
        "PREVIEW_INVALID_LIMIT_PRICE_POST_ONLY"
        | "PREVIEW_INVALID_LIMIT_PRICE"
        | "PREVIEW_LIMIT_PRICE_TOO_FAR_FROM_MARKET"
        | "PREVIEW_BREACHED_PRICE_LIMIT"
        | "PREVIEW_INVALID_PRICE_PRECISION"
        | "PREVIEW_INVALID_SIZE_PRECISION"
        | "PREVIEW_INVALID_BASE_SIZE_TOO_SMALL"
        | "PREVIEW_INVALID_BASE_SIZE_TOO_LARGE"
        | "PREVIEW_INSUFFICIENT_FUND"
        | "PREVIEW_INSUFFICIENT_LEDGER_BALANCE"
        | "PREVIEW_INVALID_LEDGER_BALANCE"
        | "PREVIEW_MISSING_PRODUCT_PRICE_BOOK"
        | "PREVIEW_INVALID_NO_LIQUIDITY"
        | "PREVIEW_UNTRADABLE_PRODUCT"
        | "PREVIEW_NOT_ALLOWED_BY_MARKET_STATE"
        | "PREVIEW_INVALID_ORDER_CONFIG"
        | "PREVIEW_MISSING_COMMISSION_RATE"
        | "PREVIEW_INVALID_COMMISSION_CONFIGURATION"
        | "UNKNOWN_PREVIEW_FAILURE_REASON"
        | "BIG_ORDER"
        | "SMALL_ORDER"
        | "DURATION_EXTENDED_BY_MARKET_CLOSE"
        | "OPEN_ORDERS_EXCEED_COMPLIANCE_PURCHASE_LIMIT_MAY_CANCEL"
        | "UNKNOWN" => value,
        _ => "UNRECOGNIZED",
    }
}

fn summary(values: &[String]) -> String {
    let codes: Vec<_> = values.iter().take(3).map(|v| code(v)).collect();
    format!("{} [{}]", values.len(), codes.join(", "))
}

pub(super) fn require_clean(p: &OrderPreview) -> Result<(), SubmitError> {
    if p.has_clean_preview() {
        return Ok(());
    }
    let id = match p.preview_id.as_deref() {
        None => "missing",
        Some(s) if s.trim().is_empty() => "blank",
        Some(_) => "present",
    };
    Err(failure(format!(
        "fresh venue preview is not clean, errors={}, warnings={}, preview_id={id}",
        summary(&p.errs),
        summary(&p.warning)
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean() -> OrderPreview {
        OrderPreview {
            errs: vec![],
            warning: vec![],
            preview_id: Some("private-id".into()),
            order_total: None,
            commission_total: None,
        }
    }

    #[test]
    fn preserves_the_id_gate() {
        let mut p = clean();
        require_clean(&p).unwrap();
        for (id, status) in [(None, "missing"), (Some("  ".into()), "blank")] {
            p.preview_id = id;
            let err = require_clean(&p).unwrap_err().to_string();
            assert!(err.contains(&format!("preview_id={status}")));
        }
    }

    #[test]
    fn warnings_alone_still_block() {
        let mut p = clean();
        p.warning.push("SMALL_ORDER".into());
        let err = require_clean(&p).unwrap_err().to_string();
        assert!(err.contains("errors=0 [], warnings=1 [SMALL_ORDER]"));
        assert!(!err.contains("private-id"));
    }

    #[test]
    fn bounds_codes_and_redacts_unknown_text() {
        let mut p = clean();
        p.errs = vec![
            "PREVIEW_INVALID_LIMIT_PRICE_POST_ONLY".into(),
            "untrusted\ntext".into(),
            "PREVIEW_PRIVATE_DATA".into(),
            "BIG_ORDER".into(),
        ];
        let err = require_clean(&p).unwrap_err().to_string();
        assert!(err.contains(
            "errors=4 [PREVIEW_INVALID_LIMIT_PRICE_POST_ONLY, UNRECOGNIZED, UNRECOGNIZED]"
        ));
        assert!(!err.contains("BIG_ORDER"));
        assert!(!err.contains("untrusted"));
        assert!(!err.contains("PRIVATE_DATA"));
        assert!(!err.contains("private-id"));
    }
}
