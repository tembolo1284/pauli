mod cancel_common;
mod common;

use std::io::Write;

use cancel_common::{
    CancelFixture, VENUE_ID, approve_cancel, cancel_rejected, canceled, connect, fill, read_cancel,
    submit_and_observe, working_venue,
};

use common::{expect_no_more_bytes, read_login, send_login, spawn_venue};

use pauli_core::lifecycle::OrderStatus;

use pauli_planck::{CancelDisposition, PaperWriteOutcome, PlanckError, inspect_cancel};

use planck_wire::CancelReason;

#[test]
fn cancellation_is_transmitted_once_and_confirmed() {
    let mut fixture = CancelFixture::new();

    let submission = fixture.base.approve(fixture.id);

    let (address, venue) = working_venue(4, |mut stream| {
        let cancel = read_cancel(&mut stream);

        assert_eq!(cancel.order_id, VENUE_ID);

        stream
            .write_all(&canceled(6, CancelReason::UserRequested).to_bytes())
            .unwrap();

        expect_no_more_bytes(&mut stream);
    });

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

    let duplicate = approve_cancel(
        &fixture.base.claims,
        &fixture.base.registry,
        &fixture.base.reports,
        fixture.id,
    );

    let result = session
        .cancel_paper(
            &fixture.base.registry,
            &fixture.base.reports,
            &fixture.base.claims,
            &mut fixture.cancels,
            approval,
        )
        .unwrap();

    assert_eq!(result.venue_order_id, VENUE_ID);
    assert_eq!(result.outcome, PaperWriteOutcome::WriteCompleted);
    assert!(result.persistence.is_ok());

    let pending = inspect_cancel(
        &fixture.cancels,
        &fixture.base.claims,
        &fixture.base.registry,
        &fixture.base.reports,
        VENUE_ID,
    )
    .unwrap();

    assert_eq!(pending.disposition, CancelDisposition::Unobserved);

    assert_eq!(pending.order_status, OrderStatus::PartiallyFilled);

    assert_eq!(pending.open_lots, Some(6));

    assert!(
        session
            .cancel_paper(
                &fixture.base.registry,
                &fixture.base.reports,
                &fixture.base.claims,
                &mut fixture.cancels,
                duplicate,
            )
            .is_err()
    );

    session
        .receive(&mut fixture.base.reports)
        .unwrap()
        .persistence
        .unwrap();

    let inspection = inspect_cancel(
        &fixture.cancels,
        &fixture.base.claims,
        &fixture.base.registry,
        &fixture.base.reports,
        VENUE_ID,
    )
    .unwrap();

    assert!(inspection.cancellation_confirmed());
    assert!(inspection.order_is_terminal());
    assert_eq!(inspection.filled_lots, 4);
    assert_eq!(inspection.cancelled_lots, 6);
    assert_eq!(inspection.open_lots, Some(0));

    session.close();

    venue.join().unwrap();
}

#[test]
fn stale_cancel_approval_requires_new_confirmation() {
    let mut fixture = CancelFixture::new();

    let submission = fixture.base.approve(fixture.id);

    let (address, venue) = working_venue(4, |mut stream| {
        stream.write_all(&fill(100, 2, 4).to_bytes()).unwrap();

        let cancel = read_cancel(&mut stream);

        assert_eq!(cancel.order_id, VENUE_ID);

        stream
            .write_all(&canceled(4, CancelReason::UserRequested).to_bytes())
            .unwrap();

        expect_no_more_bytes(&mut stream);
    });

    let mut session = connect(&fixture.base.ids, &fixture.base.reports, address);

    submit_and_observe(
        &mut session,
        &fixture.base.registry,
        &mut fixture.base.reports,
        &mut fixture.base.claims,
        submission,
        4,
    );

    let stale = approve_cancel(
        &fixture.base.claims,
        &fixture.base.registry,
        &fixture.base.reports,
        fixture.id,
    );

    session
        .receive(&mut fixture.base.reports)
        .unwrap()
        .persistence
        .unwrap();

    assert!(
        session
            .cancel_paper(
                &fixture.base.registry,
                &fixture.base.reports,
                &fixture.base.claims,
                &mut fixture.cancels,
                stale,
            )
            .is_err()
    );

    assert!(fixture.cancels.is_empty());

    let fresh = approve_cancel(
        &fixture.base.claims,
        &fixture.base.registry,
        &fixture.base.reports,
        fixture.id,
    );

    let result = session
        .cancel_paper(
            &fixture.base.registry,
            &fixture.base.reports,
            &fixture.base.claims,
            &mut fixture.cancels,
            fresh,
        )
        .unwrap();

    assert!(result.persistence.is_ok());

    session
        .receive(&mut fixture.base.reports)
        .unwrap()
        .persistence
        .unwrap();

    let inspection = inspect_cancel(
        &fixture.cancels,
        &fixture.base.claims,
        &fixture.base.registry,
        &fixture.base.reports,
        VENUE_ID,
    )
    .unwrap();

    assert_eq!(inspection.observed_open_at_approval, 4);
    assert_eq!(inspection.filled_lots, 6);
    assert_eq!(inspection.cancelled_lots, 4);

    session.close();

    venue.join().unwrap();
}

#[test]
fn cancellation_rejection_does_not_permit_retry() {
    let mut fixture = CancelFixture::new();

    let submission = fixture.base.approve(fixture.id);

    let (address, venue) = working_venue(0, |mut stream| {
        assert_eq!(read_cancel(&mut stream).order_id, VENUE_ID);

        stream.write_all(&cancel_rejected().to_bytes()).unwrap();

        expect_no_more_bytes(&mut stream);
    });

    let mut session = connect(&fixture.base.ids, &fixture.base.reports, address);

    submit_and_observe(
        &mut session,
        &fixture.base.registry,
        &mut fixture.base.reports,
        &mut fixture.base.claims,
        submission,
        0,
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

    session
        .receive(&mut fixture.base.reports)
        .unwrap()
        .persistence
        .unwrap();

    let inspection = inspect_cancel(
        &fixture.cancels,
        &fixture.base.claims,
        &fixture.base.registry,
        &fixture.base.reports,
        VENUE_ID,
    )
    .unwrap();

    assert!(matches!(
        inspection.disposition,
        CancelDisposition::Rejected(_)
    ));

    assert_eq!(inspection.order_status, OrderStatus::Working);

    let retry = approve_cancel(
        &fixture.base.claims,
        &fixture.base.registry,
        &fixture.base.reports,
        fixture.id,
    );

    assert!(
        session
            .cancel_paper(
                &fixture.base.registry,
                &fixture.base.reports,
                &fixture.base.claims,
                &mut fixture.cancels,
                retry,
            )
            .is_err()
    );

    session.close();

    venue.join().unwrap();
}

#[test]
fn incomplete_replay_blocks_cancel_transmission() {
    let mut fixture = CancelFixture::working(0);

    let approval = fixture.approve();

    let (address, venue) = spawn_venue(|mut stream| {
        read_login(&mut stream);

        send_login(&mut stream, 2, 3, 1);

        expect_no_more_bytes(&mut stream);
    });

    let mut session = connect(&fixture.base.ids, &fixture.base.reports, address);

    assert!(!session.replay_complete());

    assert!(
        session
            .cancel_paper(
                &fixture.base.registry,
                &fixture.base.reports,
                &fixture.base.claims,
                &mut fixture.cancels,
                approval,
            )
            .is_err()
    );

    assert!(fixture.cancels.is_empty());

    session.close();

    venue.join().unwrap();
}

#[test]
fn unexplained_venue_high_water_blocks_cancellation() {
    let mut fixture = CancelFixture::working(0);

    let allocated = fixture.base.register("unsubmitted-002");

    let approval = fixture.approve();

    let (address, venue) = spawn_venue(move |mut stream| {
        read_login(&mut stream);

        send_login(&mut stream, 2, 2, allocated);

        expect_no_more_bytes(&mut stream);
    });

    let mut session = connect(&fixture.base.ids, &fixture.base.reports, address);

    assert!(matches!(
        session.cancel_paper(
            &fixture.base.registry,
            &fixture.base.reports,
            &fixture.base.claims,
            &mut fixture.cancels,
            approval,
        ),
        Err(PlanckError::VenueClientIdAhead { .. })
    ));

    assert!(fixture.cancels.is_empty());

    session.close();

    venue.join().unwrap();
}
