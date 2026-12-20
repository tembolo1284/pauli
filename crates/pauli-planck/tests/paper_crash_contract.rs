#[allow(dead_code)]
#[path = "../examples/paper_crash_support/contract.rs"]
mod contract;

use contract::{MAKER_LOTS, prefix_receipt, verify_prefix, verify_terminal};
use planck_wire::{CancelReason, Canceled, OrderAccepted, VenueMessage};

const CLIENT_ID: u64 = 1;
const VENUE_ID: u64 = 16_777_216;

fn accepted() -> OrderAccepted {
    OrderAccepted {
        client_order_id: CLIENT_ID,
        order_id: VENUE_ID,
        timestamp: 100,
    }
}

fn cancelled() -> Canceled {
    Canceled {
        order_id: VENUE_ID,
        reason: CancelReason::Disconnected,
        qty: MAKER_LOTS,
        timestamp: 200,
    }
}

fn terminal_reports() -> [VenueMessage; 2] {
    [
        VenueMessage::OrderAccepted(accepted()),
        VenueMessage::Canceled(cancelled()),
    ]
}

#[test]
fn clean_failure_boundary_has_no_durable_reports() {
    verify_prefix(&[], &[]).unwrap();

    assert!(prefix_receipt().contains("maker_durable_reports=0\n"));

    assert!(prefix_receipt().contains("submission_requests=1\n"));
}

#[test]
fn observed_acceptance_invalidates_failure_boundary() {
    let reports = [VenueMessage::OrderAccepted(accepted())];

    assert!(verify_prefix(&reports, &[]).is_err());
}

#[test]
fn control_client_must_remain_untouched() {
    let control = [VenueMessage::OrderAccepted(accepted())];

    assert!(verify_prefix(&[], &control).is_err());

    assert!(verify_terminal(&terminal_reports(), &control, CLIENT_ID, VENUE_ID,).is_err());
}

#[test]
fn acceptance_and_disconnect_cancellation_are_terminal() {
    let evidence = verify_terminal(&terminal_reports(), &[], CLIENT_ID, VENUE_ID).unwrap();

    assert_eq!(evidence.venue_order_id, VENUE_ID);
    assert_eq!(evidence.cancelled_lots, MAKER_LOTS);

    let receipt = evidence.receipt();

    assert!(receipt.contains("maker_filled_lots=0\n"));
    assert!(receipt.contains("maker_cancelled_lots=10\n"));
    assert!(receipt.contains("maker_open_lots=0\n"));
    assert!(receipt.contains("recovery_submission_requests=0\n"));
    assert!(receipt.contains("recovery_cancellation_requests=0\n"));
}

#[test]
fn acceptance_alone_is_not_terminal() {
    let reports = [VenueMessage::OrderAccepted(accepted())];

    assert!(verify_terminal(&reports, &[], CLIENT_ID, VENUE_ID).is_err());
}

#[test]
fn independent_market_data_identity_must_match() {
    assert!(verify_terminal(&terminal_reports(), &[], CLIENT_ID, VENUE_ID + 1,).is_err());
}

#[test]
fn client_order_identity_must_match() {
    assert!(verify_terminal(&terminal_reports(), &[], CLIENT_ID + 1, VENUE_ID,).is_err());
}

#[test]
fn cancellation_identity_must_match() {
    let mut cancellation = cancelled();
    cancellation.order_id += 1;

    let reports = [
        VenueMessage::OrderAccepted(accepted()),
        VenueMessage::Canceled(cancellation),
    ];

    assert!(verify_terminal(&reports, &[], CLIENT_ID, VENUE_ID).is_err());
}

#[test]
fn unexpected_cancellation_reason_is_rejected() {
    let mut cancellation = cancelled();
    cancellation.reason = CancelReason::UserRequested;

    let reports = [
        VenueMessage::OrderAccepted(accepted()),
        VenueMessage::Canceled(cancellation),
    ];

    assert!(verify_terminal(&reports, &[], CLIENT_ID, VENUE_ID).is_err());
}

#[test]
fn incomplete_cancellation_is_rejected() {
    let mut cancellation = cancelled();
    cancellation.qty -= 1;

    let reports = [
        VenueMessage::OrderAccepted(accepted()),
        VenueMessage::Canceled(cancellation),
    ];

    assert!(verify_terminal(&reports, &[], CLIENT_ID, VENUE_ID).is_err());
}

#[test]
fn invalid_report_order_is_rejected() {
    let reports = [
        VenueMessage::Canceled(cancelled()),
        VenueMessage::OrderAccepted(accepted()),
    ];

    assert!(verify_terminal(&reports, &[], CLIENT_ID, VENUE_ID).is_err());
}

#[test]
fn invalid_time_ordering_is_rejected() {
    let mut cancellation = cancelled();
    cancellation.timestamp = 99;

    let reports = [
        VenueMessage::OrderAccepted(accepted()),
        VenueMessage::Canceled(cancellation),
    ];

    assert!(verify_terminal(&reports, &[], CLIENT_ID, VENUE_ID).is_err());
}

#[test]
fn extra_reports_are_not_silently_ignored() {
    let reports = [
        VenueMessage::OrderAccepted(accepted()),
        VenueMessage::Canceled(cancelled()),
        VenueMessage::Canceled(cancelled()),
    ];

    assert!(verify_terminal(&reports, &[], CLIENT_ID, VENUE_ID).is_err());
}
