mod cancel_common;
mod common;

use std::num::NonZeroU64;

use cancel_common::{
    CancelFixture, VENUE_ID, approve_cancel, cancel_rejected, canceled, connect, fill, read_cancel,
    submit_and_observe, working_venue,
};

use common::expect_no_more_bytes;

use pauli_core::lifecycle::OrderStatus;

use pauli_planck::{CancelDisposition, ReconciledBook, inspect_cancel};

use planck_wire::{CancelReason, VenueMessage};

fn claimed_fixture() -> CancelFixture {
    let mut fixture = CancelFixture::new();

    let submission = fixture.base.approve(fixture.id);

    let (address, venue) = working_venue(4, |mut stream| {
        assert_eq!(read_cancel(&mut stream).order_id, VENUE_ID);

        expect_no_more_bytes(&mut stream);
    });

    {
        let mut session = connect(&fixture.base.ids, &fixture.base.reports, address);

        submit_and_observe(
            &mut session,
            &fixture.base.registry,
            &mut fixture.base.reports,
            &mut fixture.base.claims,
            submission,
            4,
        );

        let approval = approve_cancel(
            &fixture.base.claims,
            &fixture.base.registry,
            &fixture.base.reports,
            fixture.id,
        );

        session
            .cancel_paper(
                &fixture.base.registry,
                &fixture.base.reports,
                &fixture.base.claims,
                &mut fixture.cancels,
                approval,
            )
            .unwrap()
            .persistence
            .unwrap();

        session.close();
    }

    venue.join().unwrap();

    fixture
}

#[test]
fn historical_projection_recovers_original_open_quantity() {
    let mut fixture = claimed_fixture();

    fixture.base.record(VenueMessage::Executed(fill(100, 2, 4)));

    fixture.base.record(VenueMessage::Canceled(canceled(
        4,
        CancelReason::UserRequested,
    )));

    let historical = ReconciledBook::rebuild_at(
        &fixture.base.registry,
        &fixture.base.reports,
        NonZeroU64::new(3).unwrap(),
    )
    .unwrap();

    let historical_order = historical.get(fixture.id).unwrap();

    assert_eq!(historical_order.status(), OrderStatus::PartiallyFilled);

    assert_eq!(historical_order.filled_lots(), 4);
    assert_eq!(historical_order.open_lots(), Some(6));

    let current = ReconciledBook::rebuild(&fixture.base.registry, &fixture.base.reports).unwrap();

    let current_order = current.get(fixture.id).unwrap();

    assert_eq!(current_order.status(), OrderStatus::Cancelled);

    assert_eq!(current_order.filled_lots(), 6);
    assert_eq!(current_order.cancelled_lots(), 4);
}

#[test]
fn future_historical_checkpoint_is_rejected() {
    let fixture = CancelFixture::working(4);

    assert!(
        ReconciledBook::rebuild_at(
            &fixture.base.registry,
            &fixture.base.reports,
            NonZeroU64::new(100).unwrap(),
        )
        .is_err()
    );
}

#[test]
fn duplicate_confirmation_is_economically_idempotent() {
    let mut fixture = claimed_fixture();

    let report = VenueMessage::Canceled(canceled(6, CancelReason::UserRequested));

    fixture.base.record(report);
    fixture.base.record(report);

    let inspection = inspect_cancel(
        &fixture.cancels,
        &fixture.base.claims,
        &fixture.base.registry,
        &fixture.base.reports,
        VENUE_ID,
    )
    .unwrap();

    assert!(inspection.cancellation_confirmed());
    assert_eq!(inspection.filled_lots, 4);
    assert_eq!(inspection.cancelled_lots, 6);
}

#[test]
fn conflicting_cancel_responses_block_inspection() {
    let mut fixture = claimed_fixture();

    fixture
        .base
        .record(VenueMessage::CancelRejected(cancel_rejected()));

    fixture.base.record(VenueMessage::Canceled(canceled(
        6,
        CancelReason::UserRequested,
    )));

    assert!(
        inspect_cancel(
            &fixture.cancels,
            &fixture.base.claims,
            &fixture.base.registry,
            &fixture.base.reports,
            VENUE_ID,
        )
        .is_err()
    );

    assert_eq!(fixture.base.reports.reports().len(), 4);
}

#[test]
fn foreign_cancel_response_blocks_inspection() {
    let mut fixture = claimed_fixture();

    let mut report = cancel_rejected();

    report.order_id = 999;

    fixture.base.record(VenueMessage::CancelRejected(report));

    assert!(
        inspect_cancel(
            &fixture.cancels,
            &fixture.base.claims,
            &fixture.base.registry,
            &fixture.base.reports,
            VENUE_ID,
        )
        .is_err()
    );
}

#[test]
fn missing_cancellation_claim_cannot_be_inspected() {
    let fixture = CancelFixture::working(0);

    assert!(
        inspect_cancel(
            &fixture.cancels,
            &fixture.base.claims,
            &fixture.base.registry,
            &fixture.base.reports,
            VENUE_ID,
        )
        .is_err()
    );
}

#[test]
fn unobserved_cancellation_leaves_economic_state_unchanged() {
    let fixture = claimed_fixture();

    let inspection = inspect_cancel(
        &fixture.cancels,
        &fixture.base.claims,
        &fixture.base.registry,
        &fixture.base.reports,
        VENUE_ID,
    )
    .unwrap();

    assert_eq!(inspection.disposition, CancelDisposition::Unobserved);

    assert_eq!(inspection.order_status, OrderStatus::PartiallyFilled);

    assert_eq!(inspection.filled_lots, 4);
    assert_eq!(inspection.cancelled_lots, 0);
    assert_eq!(inspection.open_lots, Some(6));
    assert!(!inspection.order_is_terminal());
}
