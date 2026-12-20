mod cancel_common;
mod common;

use std::io::Write;

use cancel_common::{
    CancelFixture, VENUE_ID, approve_cancel, cancel_rejected, canceled, connect, fill, read_cancel,
    submit_and_observe, working_venue,
};

use common::expect_no_more_bytes;

use pauli_core::lifecycle::OrderStatus;

use pauli_planck::{CancelDisposition, CancelInspection, inspect_cancel};

use planck_wire::CancelReason;

fn race_scenario<F>(venue_action: F, response_count: usize) -> CancelInspection
where
    F: FnOnce(std::net::TcpStream) + Send + 'static,
{
    let mut fixture = CancelFixture::new();

    let submission = fixture.base.approve(fixture.id);

    let (address, venue) = working_venue(4, venue_action);

    let mut session = connect(&fixture.base.ids, &fixture.base.reports, address);

    submit_and_observe(
        &mut session,
        &fixture.base.registry,
        &mut fixture.base.reports,
        &mut fixture.base.claims,
        submission,
        4,
    );

    let cancellation = approve_cancel(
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
            cancellation,
        )
        .unwrap()
        .persistence
        .unwrap();

    for _ in 0..response_count {
        session
            .receive(&mut fixture.base.reports)
            .unwrap()
            .persistence
            .unwrap();
    }

    let inspection = inspect_cancel(
        &fixture.cancels,
        &fixture.base.claims,
        &fixture.base.registry,
        &fixture.base.reports,
        VENUE_ID,
    )
    .unwrap();

    session.close();

    venue.join().unwrap();

    inspection
}

#[test]
fn additional_fill_can_race_with_cancellation() {
    let inspection = race_scenario(
        |mut stream| {
            assert_eq!(read_cancel(&mut stream).order_id, VENUE_ID);

            stream.write_all(&fill(100, 2, 4).to_bytes()).unwrap();

            stream
                .write_all(&canceled(4, CancelReason::UserRequested).to_bytes())
                .unwrap();

            expect_no_more_bytes(&mut stream);
        },
        2,
    );

    assert_eq!(inspection.observed_open_at_approval, 6);

    assert_eq!(inspection.order_status, OrderStatus::Cancelled);

    assert_eq!(inspection.filled_lots, 6);
    assert_eq!(inspection.cancelled_lots, 4);
    assert_eq!(inspection.open_lots, Some(0));
    assert!(inspection.cancellation_confirmed());
}

#[test]
fn full_fill_can_win_race_with_cancellation() {
    let inspection = race_scenario(
        |mut stream| {
            assert_eq!(read_cancel(&mut stream).order_id, VENUE_ID);

            stream.write_all(&fill(100, 6, 0).to_bytes()).unwrap();

            stream.write_all(&cancel_rejected().to_bytes()).unwrap();

            expect_no_more_bytes(&mut stream);
        },
        2,
    );

    assert_eq!(inspection.order_status, OrderStatus::Filled);

    assert_eq!(inspection.filled_lots, 10);
    assert_eq!(inspection.cancelled_lots, 0);
    assert_eq!(inspection.open_lots, Some(0));

    assert!(inspection.order_is_terminal());

    assert!(matches!(
        inspection.disposition,
        CancelDisposition::Rejected(_)
    ));

    assert!(!inspection.cancellation_confirmed());
}

#[test]
fn fill_does_not_confirm_cancellation() {
    let inspection = race_scenario(
        |mut stream| {
            read_cancel(&mut stream);

            stream.write_all(&fill(100, 6, 0).to_bytes()).unwrap();

            expect_no_more_bytes(&mut stream);
        },
        1,
    );

    assert_eq!(inspection.order_status, OrderStatus::Filled);

    assert_eq!(inspection.disposition, CancelDisposition::Unobserved);

    assert!(!inspection.cancellation_confirmed());
}

#[test]
fn disconnect_cancellation_is_not_request_confirmation() {
    let inspection = race_scenario(
        |mut stream| {
            read_cancel(&mut stream);

            // Synthetic observation of a venue-initiated
            // disconnect cancellation.
            stream
                .write_all(&canceled(6, CancelReason::Disconnected).to_bytes())
                .unwrap();

            expect_no_more_bytes(&mut stream);
        },
        1,
    );

    assert_eq!(inspection.order_status, OrderStatus::Cancelled);

    assert_eq!(inspection.filled_lots, 4);
    assert_eq!(inspection.cancelled_lots, 6);

    assert_eq!(inspection.disposition, CancelDisposition::Unobserved);

    assert!(inspection.order_is_terminal());
    assert!(!inspection.cancellation_confirmed());
}
