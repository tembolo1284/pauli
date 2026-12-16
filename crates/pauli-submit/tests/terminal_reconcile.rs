mod support;

use std::fs;
use std::path::Path;

use pauli_submit::SubmitError;
use pauli_submit::evidence::VenueEvidence;
use pauli_submit::execution::{Clock, execute_once};
use pauli_submit::guard::claim_once;
use pauli_submit::monitor::AcceptedClaim;
use pauli_submit::settlement::{SettlementUnits, audit, publish_terminal, recover_terminal};
use pauli_submit::transport::{HttpReply, SubmissionTransport, TransportFailure, TransportMode};
use serde_json::{Value, json};

struct TestClock;
impl Clock for TestClock {
    fn now_ms(&mut self) -> Result<u64, SubmitError> {
        Ok(2_300)
    }
}

struct Simulator;
impl SubmissionTransport for Simulator {
    fn mode(&self) -> TransportMode {
        TransportMode::Simulator
    }

    fn submit_once(&mut self, payload: &Value) -> Result<HttpReply, TransportFailure> {
        Ok(HttpReply {
            status: 200,
            body: serde_json::to_vec(&json!({
                "success": true,
                "success_response": {
                    "order_id": "venue-order-1",
                    "client_order_id": payload["client_order_id"],
                    "product_id": payload["product_id"],
                    "side": payload["side"]
                }
            }))
            .unwrap(),
        })
    }
}

fn accepted(directory: &Path) -> AcceptedClaim {
    let permit = claim_once(directory, support::approved(directory), 2_200).unwrap();
    let path = permit.attempt_path().to_owned();
    let receipt = execute_once(
        permit,
        &mut Simulator,
        &mut support::validator(),
        &mut TestClock,
    );
    assert!(receipt.outcome_record.is_ok());
    AcceptedClaim::load(path).unwrap()
}

fn fixture() -> (Value, Vec<Value>) {
    let raw: Value =
        serde_json::from_str(include_str!("../fixtures/terminal-evidence.json")).unwrap();
    (
        raw["order"].clone(),
        raw["pages"].as_array().unwrap().clone(),
    )
}

fn units() -> SettlementUnits {
    SettlementUnits {
        base_increment: "0.00000001".to_owned(),
        price_increment: "0.01".to_owned(),
    }
}

fn capture(claim: &AcceptedClaim, before: Value, pages: Vec<Value>, after: Value) -> VenueEvidence {
    VenueEvidence::offline(claim, 100_000, 100_100, before, pages, after).unwrap()
}

#[test]
fn partial_cancel_checkpoint_round_trip_and_tampering() {
    let scratch = support::Scratch::new();
    let claim = accepted(&scratch.0);
    let (order, pages) = fixture();
    let evidence = capture(&claim, order.clone(), pages, order);

    let evidence_path = scratch.0.join("observations.json");
    evidence.save_new(&claim, &evidence_path).unwrap();
    assert!(evidence.save_new(&claim, &evidence_path).is_err());
    let evidence = VenueEvidence::load(&claim, &evidence_path).unwrap();

    let output = scratch.0.join("terminal");
    let report = publish_terminal(&claim, &evidence, &units(), &output).unwrap();
    assert!(report.terminal_ready);
    assert_eq!(report.unique_fills, 2);
    assert_eq!(report.recovered_filled_lots, 1_000_000);
    assert_eq!(report.recovered_value, "0.99985");
    assert_eq!(report.recovered_commission, "0.003");
    assert_eq!(recover_terminal(&claim, &output).unwrap(), report);
    assert!(publish_terminal(&claim, &evidence, &units(), &output).is_err());

    fs::write(output.join("checkpoint/journal.bin"), b"damaged").unwrap();
    assert!(recover_terminal(&claim, &output).is_err());
}

#[test]
fn changed_order_during_pagination_blocks_terminal_publication() {
    let scratch = support::Scratch::new();
    let claim = accepted(&scratch.0);
    let (after, pages) = fixture();
    let mut before = after.clone();
    before["order"]["status"] = json!("OPEN");
    before["order"]["settled"] = json!(false);
    before["order"]["filled_size"] = json!("0.005");
    before["order"]["number_of_fills"] = json!("1");
    before["order"]["total_fees"] = json!("0.001");
    before["order"]["filled_value"] = json!("0.4999");

    let evidence = capture(&claim, before, pages, after);
    let report = audit(&claim, &evidence, &units()).unwrap();
    assert!(!report.stable_order);
    assert!(!report.terminal_ready);
    let output = scratch.0.join("blocked");
    assert!(publish_terminal(&claim, &evidence, &units(), &output).is_err());
    assert!(!output.exists());
}

#[test]
fn independent_quantity_count_value_and_fee_disagreements() {
    let scratch = support::Scratch::new();
    let claim = accepted(&scratch.0);
    let (order, pages) = fixture();

    for (field, value) in [
        ("filled_size", "0.015"),
        ("number_of_fills", "3"),
        ("filled_value", "1.00"),
        ("total_fees", "0.004"),
    ] {
        let mut changed = order.clone();
        changed["order"][field] = json!(value);
        let evidence = capture(&claim, changed.clone(), pages.clone(), changed);
        let report = audit(&claim, &evidence, &units()).unwrap();
        assert!(!report.terminal_ready, "{field}");
        match field {
            "filled_size" => assert!(!report.quantity_matches),
            "number_of_fills" => assert!(!report.count_matches),
            "filled_value" => assert!(!report.value_matches),
            "total_fees" => assert!(!report.fees_match),
            _ => unreachable!(),
        }
    }
}

#[test]
fn duplicate_entries_are_deduplicated_but_conflicts_fail() {
    let scratch = support::Scratch::new();
    let claim = accepted(&scratch.0);
    let (order, mut pages) = fixture();
    let duplicate = pages[0]["fills"][0].clone();
    pages[1]["fills"]
        .as_array_mut()
        .unwrap()
        .push(duplicate.clone());

    let evidence = capture(&claim, order.clone(), pages.clone(), order.clone());
    let report = audit(&claim, &evidence, &units()).unwrap();
    assert_eq!(report.unique_fills, 2);
    assert!(report.terminal_ready);

    pages[1]["fills"][1]["commission"] = json!("0.002");
    assert!(VenueEvidence::offline(&claim, 100_000, 100_100, order.clone(), pages, order).is_err());
}

#[test]
fn incomplete_pages_and_foreign_fills_fail_closed() {
    let scratch = support::Scratch::new();
    let claim = accepted(&scratch.0);
    let (order, mut pages) = fixture();

    assert!(
        VenueEvidence::offline(&claim, 1, 2, order.clone(), pages.clone(), order.clone()).is_err()
    );

    assert!(
        VenueEvidence::offline(
            &claim,
            100_000,
            100_100,
            order.clone(),
            vec![pages[0].clone()],
            order.clone()
        )
        .is_err()
    );
    pages[0]["fills"][0]["retail_portfolio_id"] = json!("foreign");
    assert!(VenueEvidence::offline(&claim, 100_000, 100_100, order.clone(), pages, order).is_err());
}

#[test]
fn unsettled_and_failed_orders_do_not_publish() {
    let scratch = support::Scratch::new();
    let claim = accepted(&scratch.0);
    let (mut order, pages) = fixture();
    order["order"]["settled"] = json!(false);
    let evidence = capture(&claim, order.clone(), pages.clone(), order.clone());
    assert!(!audit(&claim, &evidence, &units()).unwrap().terminal_ready);

    order["order"]["status"] = json!("FAILED");
    order["order"]["settled"] = json!(true);
    let evidence = capture(&claim, order.clone(), pages, order);
    assert!(!audit(&claim, &evidence, &units()).unwrap().terminal_ready);
}

#[test]
fn fully_filled_checkpoint_recovers_as_filled() {
    let scratch = support::Scratch::new();
    let claim = accepted(&scratch.0);
    let (mut order, mut pages) = fixture();
    order["order"]["status"] = json!("FILLED");
    order["order"]["filled_size"] = json!("0.02");
    order["order"]["filled_value"] = json!("1.9997");
    pages[0]["fills"][0]["size"] = json!("0.01");
    pages[1]["fills"][0]["size"] = json!("0.01");
    let evidence = capture(&claim, order.clone(), pages, order);
    let output = scratch.0.join("full");
    let report = publish_terminal(&claim, &evidence, &units(), &output).unwrap();
    assert_eq!(report.recovered_filled_lots, 2_000_000);
    assert_eq!(recover_terminal(&claim, &output).unwrap(), report);
}

#[test]
fn malformed_fee_and_wrong_journal_units_are_rejected() {
    let scratch = support::Scratch::new();
    let claim = accepted(&scratch.0);
    let (order, mut pages) = fixture();
    pages[0]["fills"][0]["commission"] = json!("-0.001");
    let evidence = capture(&claim, order.clone(), pages, order.clone());
    assert!(audit(&claim, &evidence, &units()).is_err());

    let (_, pages) = fixture();
    let evidence = capture(&claim, order.clone(), pages, order);
    let mut units = units();
    units.base_increment = "0.003".to_owned();
    assert!(audit(&claim, &evidence, &units).is_err());
}

#[test]
fn evidence_checksum_detects_modification() {
    let scratch = support::Scratch::new();
    let claim = accepted(&scratch.0);
    let (order, pages) = fixture();
    let evidence = capture(&claim, order.clone(), pages, order);
    let path = scratch.0.join("evidence.json");
    evidence.save_new(&claim, &path).unwrap();
    let mut raw: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    raw["evidence"]["finished_at_ms"] = json!(200_000);
    fs::write(&path, serde_json::to_vec(&raw).unwrap()).unwrap();
    assert!(VenueEvidence::load(&claim, &path).is_err());
}

#[cfg(feature = "live-trading")]
#[test]
fn offline_capture_cannot_access_coinbase() {
    let scratch = support::Scratch::new();
    let claim = accepted(&scratch.0);
    assert!(
        pauli_submit::evidence::capture_live(&claim, scratch.0.join("missing.env"))
            .unwrap_err()
            .to_string()
            .contains("OfflineOnly")
    );
}
