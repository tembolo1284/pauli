mod common;

use std::fs;

use common::{
    Fixture, TIMEOUT, TOKEN, client_id,
    expect_no_more_bytes, read_login, read_order,
    scope, send_login, spawn_venue,
};

use pauli_planck::{
    ClientIds, OrderRegistry, PaperClaims, PaperPlan,
    PaperWriteOutcome, PlanckError, ReportJournal,
    TcpSession,
};

use planck_wire::VenueMessage;

fn submit_without_response(
    fixture: &mut Fixture,
    id: u64,
) {
    let approval = fixture.approve(id);

    let (address, venue) = spawn_venue(move |mut stream| {
        read_login(&mut stream);

        send_login(&mut stream, 1, 1, 0);

        let order = read_order(&mut stream);

        assert_eq!(order.client_order_id, id);

        // Connection drops without acceptance or rejection.
    });

    let mut session = TcpSession::connect(
        address,
        &fixture.ids,
        Some(fixture.reports.checkpoint()),
        TOKEN,
        TIMEOUT,
    )
    .unwrap();

    let result = session.submit_paper(
        &fixture.registry,
        &fixture.reports,
        &mut fixture.claims,
        approval,
    )
    .unwrap();

    assert_eq!(
        result.outcome,
        PaperWriteOutcome::WriteCompleted
    );

    assert!(result.persistence.is_ok());

    assert!(
        session.receive(&mut fixture.reports)
            .is_err()
    );

    assert!(!session.is_open());

    venue.join().unwrap();
}

#[test]
fn durable_claim_survives_complete_restart() {
    let mut fixture = Fixture::new();

    let id = fixture.register("paper-001");

    submit_without_response(&mut fixture, id);

    let Fixture {
        ids,
        reports,
        registry,
        claims,
        directory,
        ..
    } = fixture;

    drop(claims);
    drop(registry);
    drop(reports);
    drop(ids);

    let ids = ClientIds::recover(
        &directory.join("ids.journal"),
        scope(),
        client_id(),
    )
    .unwrap();

    let reports = ReportJournal::recover(
        &directory.join("reports.journal"),
        &ids,
    )
    .unwrap();

    let registry = OrderRegistry::recover(
        &directory.join("orders.journal"),
        &ids,
        &reports,
    )
    .unwrap();

    let mut claims = PaperClaims::recover(
        &directory.join("claims.journal"),
        &registry,
        &reports,
    )
    .unwrap();

    assert!(claims.is_claimed(id));

    assert_eq!(
        claims.write_outcome(id),
        Some(PaperWriteOutcome::WriteCompleted)
    );

    let plan = PaperPlan::prepare(
        &registry,
        &reports,
        id,
        30_000,
    )
    .unwrap();

    let confirmation = plan.confirmation();

    let approval =
        plan.approve(&confirmation).unwrap();

    let (address, venue) = spawn_venue(move |mut stream| {
        read_login(&mut stream);

        send_login(&mut stream, 1, 1, id);

        expect_no_more_bytes(&mut stream);
    });

    let mut session = TcpSession::connect(
        address,
        &ids,
        Some(reports.checkpoint()),
        TOKEN,
        TIMEOUT,
    )
    .unwrap();

    assert!(
        session.submit_paper(
            &registry,
            &reports,
            &mut claims,
            approval,
        )
        .is_err()
    );

    assert_eq!(claims.len(), 1);

    session.close();

    venue.join().unwrap();
}

#[test]
fn recovered_unresolved_claim_blocks_new_identifier() {
    let mut fixture = Fixture::new();

    let first = fixture.register("paper-001");
    let second = fixture.register("paper-002");

    submit_without_response(&mut fixture, first);

    let Fixture {
        ids,
        reports,
        registry,
        claims,
        directory,
        ..
    } = fixture;

    drop(claims);

    let mut claims = PaperClaims::recover(
        &directory.join("claims.journal"),
        &registry,
        &reports,
    )
    .unwrap();

    let plan = PaperPlan::prepare(
        &registry,
        &reports,
        second,
        30_000,
    )
    .unwrap();

    let confirmation = plan.confirmation();

    let approved =
        plan.approve(&confirmation).unwrap();

    let (address, venue) = spawn_venue(|mut stream| {
        read_login(&mut stream);

        send_login(&mut stream, 1, 1, 0);

        expect_no_more_bytes(&mut stream);
    });

    let mut session = TcpSession::connect(
        address,
        &ids,
        Some(reports.checkpoint()),
        TOKEN,
        TIMEOUT,
    )
    .unwrap();

    assert!(
        session.submit_paper(
            &registry,
            &reports,
            &mut claims,
            approved,
        )
        .is_err()
    );

    assert!(claims.is_claimed(first));
    assert!(!claims.is_claimed(second));

    session.close();

    venue.join().unwrap();
}

#[test]
fn recovered_claim_without_outcome_still_blocks_send() {
    let mut fixture = Fixture::new();

    let id = fixture.register("paper-001");

    submit_without_response(&mut fixture, id);

    // Construct a separate crash-prefix fixture containing
    // only the synchronized header and claim.
    //
    // The original working journal remains untouched.
    // This models a crash before outcome persistence.
    let original = fs::read(
        fixture.directory.join("claims.journal"),
    )
    .unwrap();

    let lines: Vec<&[u8]> = original
        .split_inclusive(|byte| *byte == b'\n')
        .collect();

    assert_eq!(lines.len(), 3);

    let mut prefix = Vec::new();

    prefix.extend_from_slice(lines[0]);
    prefix.extend_from_slice(lines[1]);

    let crash_path =
        fixture.directory.join("crash-prefix.journal");

    fs::write(&crash_path, &prefix).unwrap();

    let mut recovered = PaperClaims::recover(
        &crash_path,
        &fixture.registry,
        &fixture.reports,
    )
    .unwrap();

    assert!(recovered.is_claimed(id));
    assert_eq!(recovered.write_outcome(id), None);

    let approval = fixture.approve(id);

    let (address, venue) = spawn_venue(|mut stream| {
        read_login(&mut stream);

        // A zero high-water mark does not prove
        // the original request was never transmitted.
        send_login(&mut stream, 1, 1, 0);

        expect_no_more_bytes(&mut stream);
    });

    let mut session = TcpSession::connect(
        address,
        &fixture.ids,
        Some(fixture.reports.checkpoint()),
        TOKEN,
        TIMEOUT,
    )
    .unwrap();

    assert!(
        session.submit_paper(
            &fixture.registry,
            &fixture.reports,
            &mut recovered,
            approval,
        )
        .is_err()
    );

    assert!(recovered.is_claimed(id));

    session.close();

    venue.join().unwrap();
}

#[test]
fn claim_journal_cannot_be_overwritten() {
    let fixture = Fixture::new();

    assert!(
        PaperClaims::create(
            &fixture.directory.join("claims.journal"),
            &fixture.registry,
            &fixture.reports,
        )
        .is_err()
    );
}

#[test]
fn changed_claim_bytes_are_rejected() {
    let mut fixture = Fixture::new();

    let id = fixture.register("paper-001");

    submit_without_response(&mut fixture, id);

    let Fixture {
        reports,
        registry,
        claims,
        directory,
        ..
    } = fixture;

    drop(claims);

    let path = directory.join("claims.journal");

    let mut bytes = fs::read(&path).unwrap();

    let index = bytes.len() - 2;

    bytes[index] = if bytes[index] == b'1' {
        b'2'
    } else {
        b'1'
    };

    fs::write(&path, &bytes).unwrap();

    assert!(matches!(
        PaperClaims::recover(
            &path,
            &registry,
            &reports,
        ),
        Err(PlanckError::CorruptJournal(_))
    ));

    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn missing_claim_history_cannot_be_replaced_after_reports() {
    let mut fixture = Fixture::new();

    let id = fixture.register("paper-001");

    fixture.record(
        VenueMessage::OrderAccepted(
            common::accepted(id, 55),
        ),
    );

    let replacement =
        fixture.directory.join("replacement-claims.journal");

    assert!(
        PaperClaims::create(
            &replacement,
            &fixture.registry,
            &fixture.reports,
        )
        .is_err()
    );

    assert!(!replacement.exists());
}
