//! Scripted history pages. No client, credentials or network.
use super::*;
use serde_json::{Value, json};

fn row(id: &str, status: &str) -> Value {
    json!({"order_id":"venue-1","client_order_id":id,"status":status})
}

fn check(page: Value) -> Result<(), SubmitError> {
    verify_candidate_history("candidate", |_| {
        serde_json::from_value(page.clone()).map_err(|_| failure("invalid history schema"))
    })
}

#[test]
fn terminal_orders_still_own_their_client_ids() {
    for status in ["FILLED", "CANCELLED", "EXPIRED", "FAILED"] {
        let mut order = row("candidate", status);
        order["product_id"] = json!("ETH-USD");
        let msg = check(json!({"orders":[order],"has_next":false}))
            .unwrap_err()
            .to_string();
        assert!(msg.contains("already appears"));
        assert!(!msg.contains("candidate") && !msg.contains("venue-1"));
    }
}

#[test]
fn empty_history_and_distinct_terminal_ids_pass() {
    check(json!({"orders":[],"has_next":false})).unwrap();
    check(json!({"orders":[row("candidate-1","FILLED")],"has_next":false})).unwrap();
}

#[test]
fn collision_on_later_page_stops_before_next_fetch() {
    let mut calls = 0;
    let result = verify_candidate_history("candidate", |query| {
        calls += 1;
        let mut order = row("other", "FILLED");
        match calls {
            1 => assert_eq!(query, &[("limit", "100".to_owned())]),
            2 => {
                assert_eq!(query[1], ("cursor", "page-1".to_owned()));
                order["order_id"] = json!("venue-2");
                order["client_order_id"] = json!("candidate");
            }
            _ => panic!("continued after collision"),
        }
        Ok(serde_json::from_value(json!({
            "orders":[order],"has_next":true,"cursor":format!("page-{calls}")
        }))
        .unwrap())
    });
    assert!(result.unwrap_err().to_string().contains("already appears"));
    assert_eq!(calls, 2);
}

#[test]
fn incomplete_identity_fails_closed() {
    let mut order = row("other", "FILLED");
    order.as_object_mut().unwrap().remove("client_order_id");
    assert!(check(json!({"orders":[order],"has_next":false})).is_err());
    for bad in [
        json!(null),
        json!(42),
        json!(""),
        json!(" "),
        json!("candidate "),
        json!("a\nb"),
    ] {
        order["client_order_id"] = bad;
        assert!(check(json!({"orders":[order],"has_next":false})).is_err());
    }
}

#[test]
fn invalid_candidate_stops_before_fetch() {
    for id in ["", "bad id"] {
        assert!(verify_candidate_history(id, |_| panic!("unexpected fetch")).is_err());
    }
}

#[test]
fn normal_history_guards_still_apply() {
    for page in [
        json!({"orders":[row("other","OPEN")],"has_next":false}),
        json!({"orders":[row("other","UNKNOWN")],"has_next":false}),
        json!({"orders":[row("other","FAILED")],"has_next":true}),
        json!({"orders":[],"has_next":false,"proof_token_required":true}),
        json!({"orders":[row("one","FILLED"),row("two","FILLED")],"has_next":false}),
    ] {
        assert!(check(page).is_err());
    }
}
