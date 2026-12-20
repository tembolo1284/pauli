mod common;

use std::io::Write;

use common::{
    Fixture, TIMEOUT, TOKEN, accepted,
    expect_no_more_bytes, read_login, read_order,
    send_login, spawn_venue,
};

use pauli_core::lifecycle::OrderStatus;

use pauli_planck::{
    PaperPlan, PaperWriteOutcome, PlanckError,
    ReconciledBook, TcpSession,
};

use planck_wire::{
    Executed, Liquidity, OrderRejected,
    RejectCode, Side, TimeInForce, VenueMessage,
};

#[test]
fn exact_order_is_transmitted_once_and_reconciled() {
    let mut fixture = Fixture::new();

    let id = fixture.register("paper-001");

    let approval = fixture.approve(id);
    let duplicate = fixture.approve(id);

    let (address, venue) = spawn_venue(move |mut stream| {
        let login = read_login(&mut stream);

        assert_eq!(login.epoch, 100);
        assert_eq!(login.next_report, 1);

        send_login(&mut stream, 1, 1, 0);

        let order = read_order(&mut stream);

        assert_eq!(order.client_order_id, id);
        assert_eq!(order.symbol_id, 3);
        assert_eq!(order.side, Side::Buy);
        assert_eq!(order.price, 10_004);
        assert_eq!(order.qty, 10);
        assert_eq!(order.tif, TimeInForce::Day);

        stream.write_all(
            &accepted(id, 55).to_bytes(),
        )
        .unwrap();

        let execution = Executed {
            liquidity: Liquidity::Maker,
            order_id: 55,
            match_id: 99,
            price: 10_004,
            qty: 10,
            leaves: 0,
            timestamp: 2000,
        };

        stream.write_all(&execution.to_bytes()).unwrap();

        expect_no_more_bytes(&mut stream);
    });

    let checkpoint =
        fixture.reports.checkpoint().clone();

    let mut session = TcpSession::connect(
        address,
        &fixture.ids,
        Some(&checkpoint),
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

    assert!(result.transport_error.is_none());
    assert!(result.persistence.is_ok());

    assert!(fixture.claims.is_claimed(id));

    assert_eq!(
        fixture.claims.write_outcome(id),
        Some(PaperWriteOutcome::WriteCompleted)
    );

    // The venue response has not yet been consumed.
    let before = ReconciledBook::rebuild(
        &fixture.registry,
        &fixture.reports,
    )
    .unwrap();

    assert_eq!(
        before.get(id).unwrap().status(),
        OrderStatus::Created
    );

    assert!(
        session.submit_paper(
            &fixture.registry,
            &fixture.reports,
            &mut fixture.claims,
            duplicate,
        )
        .is_err()
    );

    let observed = session.receive(
        &mut fixture.reports,
    )
    .unwrap();

    assert_eq!(
        observed.message,
        VenueMessage::OrderAccepted(
            accepted(id, 55),
        )
    );

    assert_eq!(observed.persistence.unwrap(), Some(1));

    let observed = session.receive(
        &mut fixture.reports,
    )
    .unwrap();

    assert!(matches!(
        observed.message,
        VenueMessage::Executed(_)
    ));

    assert_eq!(observed.persistence.unwrap(), Some(2));

    let book = ReconciledBook::rebuild(
        &fixture.registry,
        &fixture.reports,
    )
    .unwrap();

    let order = book.get(id).unwrap();

    assert_eq!(order.status(), OrderStatus::Filled);
    assert_eq!(order.filled_lots(), 10);
    assert_eq!(order.open_lots(), Some(0));

    session.close();

    venue.join().unwrap();
}

#[test]
fn incomplete_replay_blocks_submission() {
    let mut fixture = Fixture::new();

    let id = fixture.register("paper-001");
    let approval = fixture.approve(id);

    let (address, venue) = spawn_venue(|mut stream| {
        read_login(&mut stream);

        send_login(&mut stream, 1, 2, 0);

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

    assert!(!session.replay_complete());

    assert!(
        session.submit_paper(
            &fixture.registry,
            &fixture.reports,
            &mut fixture.claims,
            approval,
        )
        .is_err()
    );

    assert!(fixture.claims.is_empty());

    session.close();

    venue.join().unwrap();
}

#[test]
fn unobserved_prior_claim_blocks_distinct_order() {
    let mut fixture = Fixture::new();

    let first = fixture.register("paper-001");
    let second = fixture.register("paper-002");

    let first_approval = fixture.approve(first);
    let second_approval = fixture.approve(second);

    let (address, venue) = spawn_venue(move |mut stream| {
        read_login(&mut stream);

        send_login(&mut stream, 1, 1, 0);

        let order = read_order(&mut stream);

        assert_eq!(order.client_order_id, first);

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

    let result = session.submit_paper(
        &fixture.registry,
        &fixture.reports,
        &mut fixture.claims,
        first_approval,
    )
    .unwrap();

    assert_eq!(
        result.outcome,
        PaperWriteOutcome::WriteCompleted
    );

    assert!(result.persistence.is_ok());

    assert!(
        session.submit_paper(
            &fixture.registry,
            &fixture.reports,
            &mut fixture.claims,
            second_approval,
        )
        .is_err()
    );

    assert!(fixture.claims.is_claimed(first));
    assert!(!fixture.claims.is_claimed(second));

    session.close();

    venue.join().unwrap();
}

#[test]
fn unexplained_venue_high_water_blocks_send() {
    let mut fixture = Fixture::new();

    let id = fixture.register("paper-001");
    let approval = fixture.approve(id);

    let (address, venue) = spawn_venue(move |mut stream| {
        read_login(&mut stream);

        // The ID is allocated locally but no durable
        // send claim explains the venue high-water mark.
        send_login(&mut stream, 1, 1, id);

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

    assert!(matches!(
        session.submit_paper(
            &fixture.registry,
            &fixture.reports,
            &mut fixture.claims,
            approval,
        ),
        Err(PlanckError::VenueClientIdAhead { .. })
    ));

    assert!(fixture.claims.is_empty());

    session.close();

    venue.join().unwrap();
}

#[test]
fn terminal_rejection_permits_distinct_new_order() {
    let mut fixture = Fixture::new();

    let first = fixture.register("paper-001");
    let second = fixture.register("paper-002");

    let first_approval = fixture.approve(first);

    // This plan predates the first order's venue response.
    let stale_second = fixture.approve(second);

    let (address, venue) = spawn_venue(move |mut stream| {
        read_login(&mut stream);

        send_login(&mut stream, 1, 1, 0);

        let first_order = read_order(&mut stream);

        assert_eq!(first_order.client_order_id, first);

        let rejected = OrderRejected {
            reason: RejectCode::PriceOutOfBand,
            client_order_id: first,
        };

        stream.write_all(&rejected.to_bytes()).unwrap();

        let second_order = read_order(&mut stream);

        assert_eq!(second_order.client_order_id, second);

        stream.write_all(
            &accepted(second, 55).to_bytes(),
        )
        .unwrap();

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

    let first_result = session.submit_paper(
        &fixture.registry,
        &fixture.reports,
        &mut fixture.claims,
        first_approval,
    )
    .unwrap();

    assert!(first_result.persistence.is_ok());

    session.receive(&mut fixture.reports)
        .unwrap()
        .persistence
        .unwrap();

    // Approval must be refreshed after the report boundary
    // has changed, even though prior rejection is terminal.
    assert!(
        session.submit_paper(
            &fixture.registry,
            &fixture.reports,
            &mut fixture.claims,
            stale_second,
        )
        .is_err()
    );

    let plan = PaperPlan::prepare(
        &fixture.registry,
        &fixture.reports,
        second,
        30_000,
    )
    .unwrap();

    let confirmation = plan.confirmation();

    let approved =
        plan.approve(&confirmation).unwrap();

    let second_result = session.submit_paper(
        &fixture.registry,
        &fixture.reports,
        &mut fixture.claims,
        approved,
    )
    .unwrap();

    assert_eq!(
        second_result.outcome,
        PaperWriteOutcome::WriteCompleted
    );

    assert!(second_result.persistence.is_ok());

    session.receive(&mut fixture.reports)
        .unwrap()
        .persistence
        .unwrap();

    let book = ReconciledBook::rebuild(
        &fixture.registry,
        &fixture.reports,
    )
    .unwrap();

    assert_eq!(
        book.get(first).unwrap().status(),
        OrderStatus::Rejected
    );

    assert_eq!(
        book.get(second).unwrap().status(),
        OrderStatus::Working
    );

    assert_eq!(fixture.claims.len(), 2);

    session.close();

    venue.join().unwrap();
}

#[test]
fn approval_for_different_binding_cannot_transmit() {
    let mut fixture = Fixture::new();
    let mut other = Fixture::new();

    let id = fixture.register("paper-local");

    let foreign_id = other.register("paper-foreign");

    assert_eq!(id, foreign_id);

    let approval = other.approve(foreign_id);

    let (address, venue) = spawn_venue(|mut stream| {
        read_login(&mut stream);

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

    assert!(matches!(
        session.submit_paper(
            &fixture.registry,
            &fixture.reports,
            &mut fixture.claims,
            approval,
        ),
        Err(PlanckError::ApprovalMismatch)
    ));

    assert!(fixture.claims.is_empty());

    session.close();

    venue.join().unwrap();
}
