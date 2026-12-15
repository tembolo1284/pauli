use pauli_coinbase::history::{HistoricalOrder, History};
use pauli_coinbase::reconciliation::{
    ClientOrderExpectation, ClientOrderSearch, ObservedState, OrderExpectation, assess_order,
    find_client_order, order_lookup_path,
};
use pauli_core::{ClientOrderId, Side};

fn expected() -> OrderExpectation {
    OrderExpectation::new(
        "venue-order-1",
        ClientOrderId::new("pauli-order-1").unwrap(),
        "BTC-USD",
        Side::Buy,
    )
    .unwrap()
}

fn client_expected() -> ClientOrderExpectation {
    ClientOrderExpectation::new(
        ClientOrderId::new("pauli-order-1").unwrap(),
        "BTC-USD",
        Side::Buy,
    )
    .unwrap()
}

fn order(status: &str) -> HistoricalOrder {
    HistoricalOrder {
        order_id: "venue-order-1".to_owned(),
        client_order_id: "pauli-order-1".to_owned(),
        product_id: "BTC-USD".to_owned(),
        side: "BUY".to_owned(),
        status: status.to_owned(),
        filled_size: "0.00000400".to_owned(),
    }
}

fn history(orders: Vec<HistoricalOrder>) -> History {
    History::from_records("BTC-USD", orders, vec![]).unwrap()
}

#[test]
fn accepted_order_can_be_observed_after_submission_timeout() {
    let assessment = assess_order(&expected(), order("OPEN")).unwrap();

    assert_eq!(assessment.observed_state, ObservedState::Working);
    assert_eq!(assessment.order.client_order_id, "pauli-order-1");
}

#[test]
fn terminal_status_preserves_cumulative_fill_information() {
    for status in ["FILLED", "CANCELLED", "EXPIRED", "FAILED"] {
        let assessment = assess_order(&expected(), order(status)).unwrap();

        assert_eq!(assessment.observed_state, ObservedState::Terminal);
        assert_eq!(assessment.order.filled_size, "0.00000400");
    }
}

#[test]
fn pending_and_unknown_statuses_remain_unresolved() {
    for status in ["PENDING", "QUEUED", "CANCEL_QUEUED", "NEW_STATUS", ""] {
        let assessment = assess_order(&expected(), order(status)).unwrap();

        assert_eq!(assessment.observed_state, ObservedState::Unresolved);
    }
}

#[test]
fn wrong_destination_order_is_rejected() {
    let mut observed = order("OPEN");
    observed.order_id = "different-order".to_owned();

    assert!(assess_order(&expected(), observed).is_err());
}

#[test]
fn wrong_client_order_is_rejected() {
    let mut observed = order("OPEN");
    observed.client_order_id = "different-client-order".to_owned();

    assert!(assess_order(&expected(), observed).is_err());
}

#[test]
fn wrong_product_is_rejected() {
    let mut observed = order("OPEN");
    observed.product_id = "ETH-USD".to_owned();

    assert!(assess_order(&expected(), observed).is_err());
}

#[test]
fn wrong_side_is_rejected() {
    let mut observed = order("OPEN");
    observed.side = "SELL".to_owned();

    assert!(assess_order(&expected(), observed).is_err());
}

#[test]
fn path_components_cannot_escape_the_order_endpoint() {
    for value in [
        "",
        "../accounts",
        "a/b",
        "a?query=1",
        "a#fragment",
        "a%2Fb",
        "a b",
        "batch",
        "fills",
    ] {
        assert!(
            order_lookup_path(value).is_err(),
            "unexpectedly accepted {value:?}"
        );
    }

    assert!(order_lookup_path(&"a".repeat(129)).is_err());
}

#[test]
fn expected_identity_requires_a_valid_product() {
    assert!(
        OrderExpectation::new(
            "venue-order-1",
            ClientOrderId::new("pauli-order-1").unwrap(),
            "../accounts",
            Side::Buy,
        )
        .is_err()
    );
}

#[test]
fn repeated_observation_does_not_generate_incremental_fills() {
    let first = assess_order(&expected(), order("OPEN")).unwrap();
    let second = assess_order(&expected(), order("OPEN")).unwrap();

    assert_eq!(first.order, second.order);
    assert_eq!(first.observed_state, second.observed_state);
}

#[test]
fn client_search_finds_destination_order_without_known_venue_id() {
    let observed = history(vec![order("OPEN")]);

    match find_client_order(&observed, &client_expected()).unwrap() {
        ClientOrderSearch::Found(assessment) => {
            assert_eq!(assessment.order.order_id, "venue-order-1");
            assert_eq!(assessment.observed_state, ObservedState::Working);
        }
        ClientOrderSearch::NoMatch => panic!("expected matching order"),
    }
}

#[test]
fn empty_history_returns_no_match_without_rejection_claim() {
    let observed = history(vec![]);

    assert!(matches!(
        find_client_order(&observed, &client_expected()).unwrap(),
        ClientOrderSearch::NoMatch
    ));
}

#[test]
fn unrelated_client_id_is_not_selected() {
    let mut unrelated = order("OPEN");
    unrelated.client_order_id = "another-client".to_owned();

    let observed = history(vec![unrelated]);

    assert!(matches!(
        find_client_order(&observed, &client_expected()).unwrap(),
        ClientOrderSearch::NoMatch
    ));
}

#[test]
fn multiple_destination_orders_for_one_client_id_are_rejected() {
    let first = order("OPEN");
    let mut second = order("FILLED");
    second.order_id = "venue-order-2".to_owned();

    let observed = history(vec![first, second]);

    assert!(find_client_order(&observed, &client_expected()).is_err());
}

#[test]
fn repeated_identical_order_is_not_an_ambiguous_match() {
    let first = order("OPEN");
    let observed = history(vec![first.clone(), first]);

    assert!(matches!(
        find_client_order(&observed, &client_expected()).unwrap(),
        ClientOrderSearch::Found(_)
    ));
}

#[test]
fn matching_client_with_wrong_side_is_rejected() {
    let mut wrong_side = order("OPEN");
    wrong_side.side = "SELL".to_owned();

    let observed = history(vec![wrong_side]);

    assert!(find_client_order(&observed, &client_expected()).is_err());
}

#[test]
fn search_cannot_use_history_for_another_product() {
    let observed = History::from_records("ETH-USD", vec![], vec![]).unwrap();

    assert!(find_client_order(&observed, &client_expected()).is_err());
}

#[test]
fn found_pending_order_remains_unresolved() {
    let observed = history(vec![order("PENDING")]);

    match find_client_order(&observed, &client_expected()).unwrap() {
        ClientOrderSearch::Found(assessment) => {
            assert_eq!(assessment.observed_state, ObservedState::Unresolved);
        }
        ClientOrderSearch::NoMatch => panic!("expected matching order"),
    }
}
