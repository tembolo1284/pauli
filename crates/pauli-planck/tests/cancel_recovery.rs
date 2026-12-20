mod cancel_common;
mod common;

use std::fs;

use cancel_common::{
    CancelFixture, VENUE_ID, approve_cancel, canceled, connect, read_cancel, submit_and_observe,
    working_venue,
};

use common::{
    Fixture, client_id, expect_no_more_bytes, read_login, scope, send_login, spawn_venue,
};

use pauli_core::lifecycle::OrderStatus;

use pauli_planck::{
    CancelClaims, CancelDisposition, ClientIds, OrderRegistry, PaperClaims, PaperWriteOutcome,
    PlanckError, ReportJournal, inspect_cancel,
};

use planck_wire::{CancelReason, VenueMessage};

fn cancel_without_response(fixture: &mut CancelFixture) {
    let submission = fixture.base.approve(fixture.id);

    let (address, venue) = working_venue(4, |mut stream| {
        let cancel = read_cancel(&mut stream);

        assert_eq!(cancel.order_id, VENUE_ID);

        // Disconnect without a cancellation response.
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

    let result = session
        .cancel_paper(
            &fixture.base.registry,
            &fixture.base.reports,
            &fixture.base.claims,
            &mut fixture.cancels,
            approval,
        )
        .unwrap();

    assert_eq!(result.outcome, PaperWriteOutcome::WriteCompleted);

    assert!(result.persistence.is_ok());

    assert!(session.receive(&mut fixture.base.reports).is_err());

    assert!(!session.is_open());

    venue.join().unwrap();
}

#[test]
fn cancellation_claim_survives_complete_restart() {
    let mut fixture = CancelFixture::new();

    cancel_without_response(&mut fixture);

    let CancelFixture { cancels, base, id } = fixture;

    let Fixture {
        ids,
        reports,
        registry,
        claims,
        directory,
        ..
    } = base;

    drop(cancels);
    drop(claims);
    drop(registry);
    drop(reports);
    drop(ids);

    let ids = ClientIds::recover(&directory.join("ids.journal"), scope(), client_id()).unwrap();

    let reports = ReportJournal::recover(&directory.join("reports.journal"), &ids).unwrap();

    let registry =
        OrderRegistry::recover(&directory.join("orders.journal"), &ids, &reports).unwrap();

    let submissions =
        PaperClaims::recover(&directory.join("claims.journal"), &registry, &reports).unwrap();

    let mut cancels = CancelClaims::recover(
        &directory.join("cancels.journal"),
        &submissions,
        &registry,
        &reports,
    )
    .unwrap();

    assert!(cancels.is_claimed(VENUE_ID));

    let inspection = inspect_cancel(&cancels, &submissions, &registry, &reports, VENUE_ID).unwrap();

    assert_eq!(
        inspection.local_write_outcome,
        Some(PaperWriteOutcome::WriteCompleted)
    );

    assert_eq!(inspection.disposition, CancelDisposition::Unobserved);

    let approval = approve_cancel(&submissions, &registry, &reports, id);

    let (address, venue) = spawn_venue(|mut stream| {
        read_login(&mut stream);

        send_login(&mut stream, 3, 3, 1);

        expect_no_more_bytes(&mut stream);
    });

    let mut session = connect(&ids, &reports, address);

    assert!(
        session
            .cancel_paper(&registry, &reports, &submissions, &mut cancels, approval,)
            .is_err()
    );

    session.close();

    venue.join().unwrap();
}

#[test]
fn cancellation_without_outcome_remains_consumed() {
    let mut fixture = CancelFixture::new();

    cancel_without_response(&mut fixture);

    let original = fs::read(fixture.base.directory.join("cancels.journal")).unwrap();

    let lines: Vec<&[u8]> = original.split_inclusive(|byte| *byte == b'\n').collect();

    assert_eq!(lines.len(), 3);

    // Separate synthetic crash-prefix journal.
    // The original journal is not altered.
    let mut prefix = Vec::new();

    prefix.extend_from_slice(lines[0]);
    prefix.extend_from_slice(lines[1]);

    let path = fixture.base.directory.join("cancel-crash-prefix.journal");

    fs::write(&path, &prefix).unwrap();

    let mut recovered = CancelClaims::recover(
        &path,
        &fixture.base.claims,
        &fixture.base.registry,
        &fixture.base.reports,
    )
    .unwrap();

    assert!(recovered.is_claimed(VENUE_ID));
    assert_eq!(recovered.write_outcome(VENUE_ID), None);

    let approval = fixture.approve();

    let (address, venue) = spawn_venue(|mut stream| {
        read_login(&mut stream);

        send_login(&mut stream, 3, 3, 1);

        expect_no_more_bytes(&mut stream);
    });

    let mut session = connect(&fixture.base.ids, &fixture.base.reports, address);

    assert!(
        session
            .cancel_paper(
                &fixture.base.registry,
                &fixture.base.reports,
                &fixture.base.claims,
                &mut recovered,
                approval,
            )
            .is_err()
    );

    session.close();

    venue.join().unwrap();
}

#[test]
fn historical_cancel_claim_recovers_after_terminal_report() {
    let mut fixture = CancelFixture::new();

    cancel_without_response(&mut fixture);

    // Model a cancellation confirmation recovered later.
    fixture.base.record(VenueMessage::Canceled(canceled(
        6,
        CancelReason::UserRequested,
    )));

    let CancelFixture { cancels, base, .. } = fixture;

    drop(cancels);

    let recovered = CancelClaims::recover(
        &base.directory.join("cancels.journal"),
        &base.claims,
        &base.registry,
        &base.reports,
    )
    .unwrap();

    let inspection = inspect_cancel(
        &recovered,
        &base.claims,
        &base.registry,
        &base.reports,
        VENUE_ID,
    )
    .unwrap();

    assert!(inspection.cancellation_confirmed());

    assert_eq!(inspection.order_status, OrderStatus::Cancelled);

    assert_eq!(inspection.observed_open_at_approval, 6);
    assert_eq!(inspection.filled_lots, 4);
    assert_eq!(inspection.cancelled_lots, 6);
}

#[test]
fn changed_cancellation_journal_is_rejected() {
    let mut fixture = CancelFixture::new();

    cancel_without_response(&mut fixture);

    let CancelFixture { cancels, base, .. } = fixture;

    drop(cancels);

    let path = base.directory.join("cancels.journal");

    let mut bytes = fs::read(&path).unwrap();

    let index = bytes.len() - 2;

    bytes[index] = if bytes[index] == b'0' { b'1' } else { b'0' };

    fs::write(&path, &bytes).unwrap();

    assert!(matches!(
        CancelClaims::recover(&path, &base.claims, &base.registry, &base.reports,),
        Err(PlanckError::CorruptJournal(_))
    ));

    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn new_cancel_journal_cannot_replace_historical_claims() {
    let fixture = CancelFixture::working(0);

    let replacement = fixture.base.directory.join("replacement-cancels.journal");

    assert!(
        CancelClaims::create(
            &replacement,
            &fixture.base.claims,
            &fixture.base.registry,
            &fixture.base.reports,
        )
        .is_err()
    );

    assert!(!replacement.exists());
}
