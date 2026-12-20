#[path = "../examples/paper_execution_support/contract.rs"]
mod contract;

#[path = "../examples/paper_execution_support/input.rs"]
mod input;

#[path = "../examples/paper_interruption_support/contract.rs"]
mod interruption_contract;

#[path = "../examples/paper_interruption_support/stage.rs"]
mod stage;

use contract::{CANCEL_LOTS, PRICE_TICKS, TAKER_LOTS};

use input::Mode;

use interruption_contract::{terminal_receipt, verify_disconnected, verify_interrupted};

use planck_wire::{CancelReason, Canceled, Executed, Liquidity, OrderAccepted, VenueMessage};

use stage::{Stage, parse};

const MAKER_ORDER: u64 = 16777216;
const TAKER_ORDER: u64 = 33554433;
const MATCH_ID: u64 = 1;

fn maker() -> Vec<VenueMessage> {
    vec![
        VenueMessage::OrderAccepted(OrderAccepted {
            client_order_id: 1,
            order_id: MAKER_ORDER,
            timestamp: 10,
        }),
        VenueMessage::Executed(Executed {
            liquidity: Liquidity::Maker,
            order_id: MAKER_ORDER,
            match_id: MATCH_ID,
            price: PRICE_TICKS,
            qty: TAKER_LOTS,
            leaves: CANCEL_LOTS,
            timestamp: 20,
        }),
        VenueMessage::Canceled(Canceled {
            reason: CancelReason::Disconnected,
            order_id: MAKER_ORDER,
            qty: CANCEL_LOTS,
            timestamp: 30,
        }),
    ]
}

fn taker() -> Vec<VenueMessage> {
    vec![
        VenueMessage::OrderAccepted(OrderAccepted {
            client_order_id: 1,
            order_id: TAKER_ORDER,
            timestamp: 15,
        }),
        VenueMessage::Executed(Executed {
            liquidity: Liquidity::Taker,
            order_id: TAKER_ORDER,
            match_id: MATCH_ID,
            price: PRICE_TICKS,
            qty: TAKER_LOTS,
            leaves: 0,
            timestamp: 20,
        }),
    ]
}

fn change_fill(reports: &mut [VenueMessage], change: impl FnOnce(&mut Executed)) {
    let VenueMessage::Executed(fill) = &mut reports[1] else {
        panic!("fixture execution missing");
    };

    change(fill);
}

fn change_cancel(reports: &mut [VenueMessage], change: impl FnOnce(&mut Canceled)) {
    let VenueMessage::Canceled(cancel) = &mut reports[2] else {
        panic!("fixture cancellation missing");
    };

    change(cancel);
}

#[test]
fn interrupted_prefix_contains_only_maker_acceptance() {
    let maker_reports = maker();

    let evidence = verify_interrupted(&maker_reports[..1], &taker(), 1, 1).unwrap();

    assert_eq!(evidence.expected_trade.maker_order_id, MAKER_ORDER,);

    assert_eq!(evidence.expected_trade.taker_order_id, TAKER_ORDER,);

    assert_eq!(evidence.expected_trade.match_id, MATCH_ID,);

    assert!(
        evidence
            .receipt()
            .contains("maker_execution_observed=false\n")
    );

    assert!(evidence.receipt().contains("maker_durable_reports=1\n"));
}

#[test]
fn already_observed_maker_fill_is_not_interruption_prefix() {
    let reports = maker();

    assert!(verify_interrupted(&reports[..2], &taker(), 1, 1,).is_err());

    assert!(verify_interrupted(&reports, &taker(), 1, 1,).is_err());
}

#[test]
fn missing_taker_execution_is_rejected() {
    let reports = maker();
    let taker_reports = taker();

    assert!(verify_interrupted(&reports[..1], &taker_reports[..1], 1, 1,).is_err());
}

#[test]
fn incomplete_taker_fill_is_rejected() {
    let reports = maker();
    let mut other = taker();

    change_fill(&mut other, |fill| {
        fill.qty -= 1;
        fill.leaves = 1;
    });

    assert!(verify_interrupted(&reports[..1], &other, 1, 1,).is_err());
}

#[test]
fn wrong_taker_identity_is_rejected() {
    let reports = maker();

    assert!(verify_interrupted(&reports[..1], &taker(), 1, 2,).is_err());

    let mut other = taker();

    change_fill(&mut other, |fill| {
        fill.order_id = MAKER_ORDER;
    });

    assert!(verify_interrupted(&reports[..1], &other, 1, 1,).is_err());
}

#[test]
fn missing_maker_report_cannot_publish_terminal_state() {
    let reports = maker();

    assert!(verify_disconnected(&reports[..1], &taker(), 1, 1,).is_err());

    assert!(verify_disconnected(&reports[..2], &taker(), 1, 1,).is_err());
}

#[test]
fn disconnect_recovery_conserves_quantity() {
    let evidence = verify_disconnected(&maker(), &taker(), 1, 1).unwrap();

    assert_eq!(evidence.trade.filled_lots, 4);
    assert_eq!(evidence.cancelled_lots, 6);

    let receipt = terminal_receipt(evidence);

    assert!(receipt.contains("maker_cancel_reason=disconnected\n"));

    assert!(receipt.contains("explicit_cancellation_requests=0\n"));

    assert!(receipt.contains("maker_open_lots=0\n"));
    assert!(receipt.contains("taker_open_lots=0\n"));
}

#[test]
fn explicit_cancellation_is_not_disconnect_cancellation() {
    let mut reports = maker();

    change_cancel(&mut reports, |cancel| {
        cancel.reason = CancelReason::UserRequested;
    });

    assert!(verify_disconnected(&reports, &taker(), 1, 1,).is_err());
}

#[test]
fn recovered_fill_must_match_taker_observation() {
    let mut reports = maker();

    change_fill(&mut reports, |fill| {
        fill.match_id += 1;
    });

    assert!(verify_disconnected(&reports, &taker(), 1, 1,).is_err());
}

#[test]
fn recovered_cancellation_must_match_identity_and_quantity() {
    let mut foreign = maker();

    change_cancel(&mut foreign, |cancel| {
        cancel.order_id = TAKER_ORDER;
    });

    assert!(verify_disconnected(&foreign, &taker(), 1, 1,).is_err());

    let mut wrong_quantity = maker();

    change_cancel(&mut wrong_quantity, |cancel| {
        cancel.qty -= 1;
    });

    assert!(verify_disconnected(&wrong_quantity, &taker(), 1, 1,).is_err());
}

#[test]
fn additional_reports_fail_closed() {
    let mut reports = maker();

    reports.push(reports[2]);

    assert!(verify_disconnected(&reports, &taker(), 1, 1,).is_err());
}

#[test]
fn stage_parser_separates_interrupt_recover_and_verify() {
    for (name, expected, expected_mode) in [
        ("interrupt", Stage::Interrupt, Mode::Execute),
        ("recover", Stage::Recover, Mode::Recover),
        ("verify", Stage::Verify, Mode::Recover),
    ] {
        let (stage, input) = parse(
            [name, "127.0.0.1:9000", "/tmp/run-fictional/pauli-state"].map(str::to_owned),
            "7 8",
        )
        .unwrap();

        assert_eq!(stage, expected);
        assert_eq!(input.mode, expected_mode);
        assert_eq!(input.endpoint.port(), 9000);
        assert_eq!(input.tokens, [7, 8]);

        assert_eq!(input.state_dir.file_name().unwrap(), "pauli-state",);
    }
}

#[test]
fn stage_parser_rejects_execute_and_remote_addresses() {
    for (name, address) in [
        ("execute", "127.0.0.1:9000"),
        ("interrupt", "192.0.2.10:9000"),
        ("verify", "0.0.0.0:9000"),
        ("recover", "127.0.0.1:0"),
    ] {
        assert!(
            parse(
                [name, address, "/tmp/run-fictional/pauli-state",].map(str::to_owned),
                "7 8",
            )
            .is_err()
        );
    }
}
