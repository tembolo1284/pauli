//! Offline regression tests for the restricted Coinbase transport.
//!
//! All credentials, identifiers, responses and order histories
//! in this module are fictional.
//!
//! No Coinbase network connections are opened.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::{Signature, SigningKey};
use serde_json::Value;

use super::credentials::{Credentials, valid_key_id};
use super::endpoints::{
    CANCEL, FILLS, HISTORY, HOST, LOOKUP_PREFIX, ORDERS,
    PERMISSIONS, allowed_request, endpoint_name,
};
use super::history::{
    HISTORY_PAGE_SIZE, MAX_HISTORY_PAGES, HistoryOrder,
    HistoryPage, terminal_order_status, verify_clear_history,
};
use super::permissions::TradingKeyInfo;
use super::signing::sign_request;

use crate::failure;

fn order(id: &str, status: &str) -> HistoryOrder {
    HistoryOrder {
        order_id: id.to_owned(),
        status: status.to_owned(),
    }
}

fn page(
    orders: Vec<HistoryOrder>,
    has_next: bool,
    cursor: Option<&str>,
) -> HistoryPage {
    HistoryPage {
        orders,
        has_next,
        cursor: cursor.map(str::to_owned),
        proof_token_required: false,
    }
}

fn fictional_credentials() -> Credentials {
    Credentials {
        key_id: "fictional-test-key".to_owned(),
        signing_key: SigningKey::from_bytes(&[7_u8; 32]),
    }
}

#[test]
fn allowlist_exposes_only_required_paths() {
    assert!(allowed_request("POST", ORDERS));
    assert!(allowed_request("GET", PERMISSIONS));
    assert!(allowed_request("GET", HISTORY));
    assert!(allowed_request("GET", FILLS));
    assert!(allowed_request("POST", CANCEL));

    assert!(!allowed_request(
        "POST",
        "/api/v3/brokerage/portfolios/move_funds"
    ));

    assert!(allowed_request(
        "GET",
        &format!("{LOOKUP_PREFIX}venue-order-1")
    ));

    assert!(!allowed_request(
        "GET",
        &format!("{LOOKUP_PREFIX}../accounts")
    ));

    assert!(!allowed_request(
        "GET",
        &format!("{LOOKUP_PREFIX}order?x=1")
    ));

    assert!(!allowed_request("POST", FILLS));

    assert!(!allowed_request(
        "POST",
        &format!("{LOOKUP_PREFIX}venue-order-1")
    ));

    assert!(!allowed_request("DELETE", ORDERS));
    assert!(!allowed_request("POST", HISTORY));
    assert!(!allowed_request("POST", PERMISSIONS));
}

#[test]
fn trading_permissions_require_both_view_and_trade() {
    for (can_view, can_trade, can_transfer) in [
        (true, false, false),
        (false, true, false),
        (true, true, true),
        (false, false, false),
    ] {
        assert!(
            TradingKeyInfo {
                can_view,
                can_trade,
                can_transfer,
                portfolio_uuid: "portfolio".to_owned(),
            }
            .validate()
            .is_err()
        );
    }

    assert!(
        TradingKeyInfo {
            can_view: true,
            can_trade: true,
            can_transfer: false,
            portfolio_uuid: "portfolio".to_owned(),
        }
        .validate()
        .is_ok()
    );

    assert!(
        TradingKeyInfo {
            can_view: true,
            can_trade: true,
            can_transfer: false,
            portfolio_uuid: String::new(),
        }
        .validate()
        .is_err()
    );
}

#[test]
fn read_only_permissions_are_strict() {
    assert!(
        TradingKeyInfo {
            can_view: true,
            can_trade: false,
            can_transfer: false,
            portfolio_uuid: "portfolio".to_owned(),
        }
        .validate_read_only()
        .is_ok()
    );

    for (can_view, can_trade, can_transfer) in [
        (false, false, false),
        (true, true, false),
        (true, false, true),
        (true, true, true),
    ] {
        assert!(
            TradingKeyInfo {
                can_view,
                can_trade,
                can_transfer,
                portfolio_uuid: "portfolio".to_owned(),
            }
            .validate_read_only()
            .is_err()
        );
    }

    assert!(
        TradingKeyInfo {
            can_view: true,
            can_trade: false,
            can_transfer: false,
            portfolio_uuid: String::new(),
        }
        .validate_read_only()
        .is_err()
    );
}

#[test]
fn terminal_status_classification_is_conservative() {
    for status in [
        "FILLED",
        "CANCELLED",
        "EXPIRED",
        "FAILED",
    ] {
        assert!(terminal_order_status(status));
    }

    for status in [
        "OPEN",
        "PENDING",
        "QUEUED",
        "CANCEL_QUEUED",
        "EDIT_QUEUED",
        "UNKNOWN_ORDER_STATUS",
        "",
        "UNKNOWN_FUTURE_STATUS",
    ] {
        assert!(!terminal_order_status(status));
    }
}

#[test]
fn empty_complete_history_is_clear() {
    let mut calls = 0;

    let result = verify_clear_history(|query| {
        calls += 1;

        assert_eq!(
            query,
            &[("limit", HISTORY_PAGE_SIZE.to_string())]
        );

        Ok(page(Vec::new(), false, None))
    });

    assert!(result.is_ok());
    assert_eq!(calls, 1);
}

#[test]
fn terminal_history_is_clear() {
    let result = verify_clear_history(|_| {
        Ok(page(
            vec![
                order("order-1", "FILLED"),
                order("order-2", "CANCELLED"),
                order("order-3", "EXPIRED"),
                order("order-4", "FAILED"),
            ],
            false,
            None,
        ))
    });

    assert!(result.is_ok());
}

#[test]
fn nonterminal_order_blocks_admission() {
    for status in [
        "OPEN",
        "PENDING",
        "QUEUED",
        "CANCEL_QUEUED",
        "EDIT_QUEUED",
        "UNKNOWN_ORDER_STATUS",
    ] {
        let result = verify_clear_history(|_| {
            Ok(page(
                vec![order("working-order", status)],
                false,
                None,
            ))
        });

        assert!(result.is_err());
    }
}

#[test]
fn pagination_is_followed_to_completion() {
    let mut calls = 0;

    let result = verify_clear_history(|query| {
        calls += 1;

        match calls {
            1 => {
                assert_eq!(query.len(), 1);

                Ok(page(
                    vec![order("order-1", "FILLED")],
                    true,
                    Some("next-page"),
                ))
            }
            2 => {
                assert_eq!(
                    query,
                    &[
                        (
                            "limit",
                            HISTORY_PAGE_SIZE.to_string(),
                        ),
                        ("cursor", "next-page".to_owned()),
                    ]
                );

                Ok(page(
                    vec![order("order-2", "CANCELLED")],
                    false,
                    None,
                ))
            }
            _ => panic!("unexpected additional page"),
        }
    });

    assert!(result.is_ok());
    assert_eq!(calls, 2);
}

#[test]
fn later_page_open_order_blocks_admission() {
    let mut calls = 0;

    let result = verify_clear_history(|_| {
        calls += 1;

        if calls == 1 {
            Ok(page(
                vec![order("order-1", "FILLED")],
                true,
                Some("next-page"),
            ))
        } else {
            Ok(page(
                vec![order("order-2", "OPEN")],
                false,
                None,
            ))
        }
    });

    assert!(result.is_err());
    assert_eq!(calls, 2);
}

#[test]
fn missing_continuation_cursor_fails_closed() {
    let result = verify_clear_history(|_| {
        Ok(page(
            vec![order("order-1", "FILLED")],
            true,
            None,
        ))
    });

    assert!(result.is_err());
}

#[test]
fn empty_continuation_page_fails_closed() {
    let result = verify_clear_history(|_| {
        Ok(page(
            Vec::new(),
            true,
            Some("next-page"),
        ))
    });

    assert!(result.is_err());
}

#[test]
fn repeated_cursor_fails_closed() {
    let mut calls = 0;

    let result = verify_clear_history(|_| {
        calls += 1;

        Ok(page(
            vec![order(
                &format!("order-{calls}"),
                "FILLED",
            )],
            true,
            Some("repeated-page"),
        ))
    });

    assert!(result.is_err());
    assert_eq!(calls, 2);
}

#[test]
fn repeated_order_identity_fails_closed() {
    let mut calls = 0;

    let result = verify_clear_history(|_| {
        calls += 1;

        Ok(page(
            vec![order("duplicate-order", "FILLED")],
            true,
            Some(&format!("page-{calls}")),
        ))
    });

    assert!(result.is_err());
    assert_eq!(calls, 2);
}

#[test]
fn invalid_order_identity_fails_closed() {
    let result = verify_clear_history(|_| {
        Ok(page(
            vec![order("", "FILLED")],
            false,
            None,
        ))
    });

    assert!(result.is_err());
}

#[test]
fn additional_authentication_blocks_admission() {
    let result = verify_clear_history(|_| {
        Ok(HistoryPage {
            orders: Vec::new(),
            has_next: false,
            cursor: None,
            proof_token_required: true,
        })
    });

    assert!(result.is_err());
}

#[test]
fn history_transport_error_fails_closed() {
    let mut calls = 0;

    let result = verify_clear_history(|_| {
        calls += 1;

        Err(failure("fictional HTTP 400"))
    });

    assert!(result.is_err());
    assert_eq!(calls, 1);
}

#[test]
fn page_limit_fails_closed() {
    let mut calls = 0;

    let result = verify_clear_history(|_| {
        calls += 1;

        Ok(page(
            vec![order(
                &format!("order-{calls}"),
                "FILLED",
            )],
            true,
            Some(&format!("cursor-{calls}")),
        ))
    });

    assert!(result.is_err());
    assert_eq!(calls, MAX_HISTORY_PAGES);
}

#[test]
fn oversized_history_page_fails_closed() {
    let result = verify_clear_history(|_| {
        let orders = (0..=HISTORY_PAGE_SIZE)
            .map(|index| {
                order(
                    &format!("order-{index}"),
                    "FILLED",
                )
            })
            .collect();

        Ok(page(orders, false, None))
    });

    assert!(result.is_err());
}

#[test]
fn invalid_continuation_cursor_fails_closed() {
    let oversized_cursor = "x".repeat(4097);

    for cursor in ["", oversized_cursor.as_str()] {
        let result = verify_clear_history(|_| {
            Ok(page(
                vec![order("order-1", "FILLED")],
                true,
                Some(cursor),
            ))
        });

        assert!(result.is_err());
    }
}

#[test]
fn diagnostics_do_not_include_order_identifiers() {
    assert_eq!(
        endpoint_name(PERMISSIONS),
        "key-permissions"
    );

    assert_eq!(
        endpoint_name(HISTORY),
        "order-history"
    );

    assert_eq!(
        endpoint_name(FILLS),
        "fill-history"
    );

    assert_eq!(
        endpoint_name(
            &format!(
                "{LOOKUP_PREFIX}fictional-private-order"
            )
        ),
        "order-lookup"
    );
}

#[test]
fn standalone_key_identifiers_remain_supported() {
    assert!(valid_key_id("standalone-key-id"));

    assert!(valid_key_id(
        "organizations/example-org/apiKeys/example-key"
    ));

    assert!(!valid_key_id(""));
    assert!(!valid_key_id("../invalid"));
    assert!(!valid_key_id("invalid?key=value"));
}

#[test]
fn incomplete_history_schema_is_rejected() {
    assert!(
        serde_json::from_str::<HistoryPage>(
            r#"{"orders":[]}"#
        )
        .is_err()
    );

    assert!(
        serde_json::from_str::<HistoryPage>(
            r#"{
                "orders":[{"order_id":"order-1"}],
                "has_next":false
            }"#
        )
        .is_err()
    );
}

#[test]
fn view_only_credentials_cannot_sign_order_mutations() {
    let credentials = fictional_credentials();

    assert!(
        sign_request(
            &credentials,
            "POST",
            ORDERS,
            true,
        )
        .is_err()
    );

    assert!(
        sign_request(
            &credentials,
            "POST",
            CANCEL,
            true,
        )
        .is_err()
    );

    assert!(
        sign_request(
            &credentials,
            "POST",
            "/api/v3/brokerage/portfolios/move_funds",
            false,
        )
        .is_err()
    );
}

#[test]
fn jwt_signature_and_request_binding_are_valid() {
    let credentials = fictional_credentials();

    let token = sign_request(
        &credentials,
        "GET",
        PERMISSIONS,
        true,
    )
    .expect("fictional token generation");

    let parts: Vec<_> = token.split('.').collect();

    assert_eq!(parts.len(), 3);

    let header: Value = serde_json::from_slice(
        &URL_SAFE_NO_PAD
            .decode(parts[0])
            .expect("decode JWT header"),
    )
    .expect("parse JWT header");

    let claims: Value = serde_json::from_slice(
        &URL_SAFE_NO_PAD
            .decode(parts[1])
            .expect("decode JWT claims"),
    )
    .expect("parse JWT claims");

    assert_eq!(
        header["alg"].as_str(),
        Some("EdDSA")
    );

    assert_eq!(
        header["typ"].as_str(),
        Some("JWT")
    );

    assert_eq!(
        header["kid"].as_str(),
        Some(credentials.key_id.as_str())
    );

    assert_eq!(
        claims["sub"].as_str(),
        Some(credentials.key_id.as_str())
    );

    assert_eq!(
        claims["iss"].as_str(),
        Some("cdp")
    );

    let expected_uri =
        format!("GET {HOST}{PERMISSIONS}");

    assert_eq!(
        claims["uri"].as_str(),
        Some(expected_uri.as_str())
    );

    let not_before = claims["nbf"]
        .as_u64()
        .expect("not-before timestamp");

    let expiry = claims["exp"]
        .as_u64()
        .expect("expiry timestamp");

    assert_eq!(expiry - not_before, 120);

    let nonce = header["nonce"]
        .as_str()
        .expect("JWT nonce");

    let decoded_nonce = URL_SAFE_NO_PAD
        .decode(nonce)
        .expect("decode JWT nonce");

    assert_eq!(decoded_nonce.len(), 32);

    let signature_bytes = URL_SAFE_NO_PAD
        .decode(parts[2])
        .expect("decode JWT signature");

    let signature = Signature::from_slice(
        &signature_bytes,
    )
    .expect("parse Ed25519 signature");

    let signed_message =
        format!("{}.{}", parts[0], parts[1]);

    credentials
        .signing_key
        .verifying_key()
        .verify_strict(
            signed_message.as_bytes(),
            &signature,
        )
        .expect("verify Ed25519 signature");
}
