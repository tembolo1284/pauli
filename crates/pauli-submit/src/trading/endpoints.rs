//! Restricted Coinbase Advanced Trade endpoints.
//!
//! The allowlist deliberately exposes only operations required
//! for supervised execution and reconciliation.
//!
//! Diagnostic labels never contain actual order identifiers,
//! query parameters, portfolio identifiers or credentials.

use pauli_coinbase::reconciliation::order_lookup_path;

pub(super) const HOST: &str = "api.coinbase.com";

pub(super) const PERMISSIONS: &str =
    "/api/v3/brokerage/key_permissions";

pub(super) const HISTORY: &str =
    "/api/v3/brokerage/orders/historical/batch";

pub(super) const ORDERS: &str =
    "/api/v3/brokerage/orders";

pub(super) const CANCEL: &str =
    "/api/v3/brokerage/orders/batch_cancel";

pub(super) const FILLS: &str =
    "/api/v3/brokerage/orders/historical/fills";

pub(super) const LOOKUP_PREFIX: &str =
    "/api/v3/brokerage/orders/historical/";

/// Determine whether a method and path are supported by the
/// restricted execution transport.
///
/// Credential-specific permissions are enforced separately.
///
/// Arbitrary endpoints, fund transfers, portfolio mutations and
/// unsupported HTTP methods are forbidden.
pub(super) fn allowed_request(
    method: &str,
    path: &str,
) -> bool {
    match method {
        "GET" => {
            matches!(path, PERMISSIONS | HISTORY | FILLS)
                || path
                    .strip_prefix(LOOKUP_PREFIX)
                    .is_some_and(|id| {
                        order_lookup_path(id).is_ok()
                    })
        }

        "POST" => matches!(path, ORDERS | CANCEL),

        _ => false,
    }
}

/// Return a fixed, non-sensitive diagnostic label.
///
/// Actual venue order identifiers and query parameters are never
/// included in these labels.
pub(super) fn endpoint_name(path: &str) -> &'static str {
    match path {
        PERMISSIONS => "key-permissions",

        HISTORY => "order-history",

        FILLS => "fill-history",

        ORDERS => "orders",

        CANCEL => "batch-cancel",

        _ if path.starts_with(LOOKUP_PREFIX) => {
            "order-lookup"
        }

        _ => "unsupported-endpoint",
    }
}
