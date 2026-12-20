//! Shared cancellation integration-test helpers.

#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::thread::JoinHandle;

use pauli_planck::{
    ApprovedCancelPlan, ApprovedPaperPlan, CancelClaims, CancelPlan, ClientIds, OrderRegistry,
    PaperClaims, PaperWriteOutcome, ReportJournal, TcpSession,
};

use planck_wire::{
    CancelOrder, CancelReason, CancelRejected, Canceled, Executed, Liquidity, Message, RejectCode,
    VenueMessage,
};

use super::common::{
    Fixture, TIMEOUT, TOKEN, accepted, expect_no_more_bytes, read_login, read_order, send_login,
    spawn_venue,
};

pub const VENUE_ID: u64 = 55;

pub struct CancelFixture {
    pub cancels: CancelClaims,
    pub base: Fixture,
    pub id: u64,
}

impl CancelFixture {
    pub fn new() -> Self {
        let mut base = Fixture::new();

        let cancels = CancelClaims::create(
            &base.directory.join("cancels.journal"),
            &base.claims,
            &base.registry,
            &base.reports,
        )
        .unwrap();

        let id = base.register("paper-cancel-001");

        Self { cancels, base, id }
    }

    pub fn working(initial_fill: u32) -> Self {
        let mut fixture = Self::new();

        let approval = fixture.base.approve(fixture.id);

        let (address, venue) = working_venue(initial_fill, |mut stream| {
            expect_no_more_bytes(&mut stream);
        });

        {
            let mut session = connect(&fixture.base.ids, &fixture.base.reports, address);

            submit_and_observe(
                &mut session,
                &fixture.base.registry,
                &mut fixture.base.reports,
                &mut fixture.base.claims,
                approval,
                initial_fill,
            );

            session.close();
        }

        venue.join().unwrap();

        fixture
    }

    pub fn plan(&self) -> CancelPlan {
        CancelPlan::prepare(
            &self.base.claims,
            &self.base.registry,
            &self.base.reports,
            self.id,
            30_000,
        )
        .unwrap()
    }

    pub fn approve(&self) -> ApprovedCancelPlan {
        approve_cancel(
            &self.base.claims,
            &self.base.registry,
            &self.base.reports,
            self.id,
        )
    }
}

pub fn connect<'a>(
    ids: &'a ClientIds,
    reports: &ReportJournal,
    address: SocketAddr,
) -> TcpSession<'a> {
    TcpSession::connect(address, ids, Some(reports.checkpoint()), TOKEN, TIMEOUT).unwrap()
}

pub fn working_venue<F>(initial_fill: u32, action: F) -> (SocketAddr, JoinHandle<()>)
where
    F: FnOnce(TcpStream) + Send + 'static,
{
    assert!(initial_fill < 10);

    spawn_venue(move |mut stream| {
        read_login(&mut stream);

        send_login(&mut stream, 1, 1, 0);

        let order = read_order(&mut stream);

        assert_eq!(order.client_order_id, 1);
        assert_eq!(order.qty, 10);

        stream.write_all(&accepted(1, VENUE_ID).to_bytes()).unwrap();

        if initial_fill > 0 {
            stream
                .write_all(&fill(99, initial_fill, 10 - initial_fill).to_bytes())
                .unwrap();
        }

        action(stream);
    })
}

pub fn submit_and_observe(
    session: &mut TcpSession<'_>,
    registry: &OrderRegistry,
    reports: &mut ReportJournal,
    submissions: &mut PaperClaims,
    approval: ApprovedPaperPlan,
    initial_fill: u32,
) {
    let result = session
        .submit_paper(registry, reports, submissions, approval)
        .unwrap();

    assert_eq!(result.outcome, PaperWriteOutcome::WriteCompleted);

    assert!(result.persistence.is_ok());

    let observed = session.receive(reports).unwrap();

    assert!(matches!(observed.message, VenueMessage::OrderAccepted(_)));

    observed.persistence.unwrap();

    if initial_fill > 0 {
        let observed = session.receive(reports).unwrap();

        assert!(matches!(observed.message, VenueMessage::Executed(_)));

        observed.persistence.unwrap();
    }
}

pub fn approve_cancel(
    submissions: &PaperClaims,
    registry: &OrderRegistry,
    reports: &ReportJournal,
    id: u64,
) -> ApprovedCancelPlan {
    let plan = CancelPlan::prepare(submissions, registry, reports, id, 30_000).unwrap();

    let confirmation = plan.confirmation();

    plan.approve(&confirmation).unwrap()
}

pub fn read_cancel(stream: &mut TcpStream) -> CancelOrder {
    let mut bytes = [0_u8; CancelOrder::SIZE];

    stream.read_exact(&mut bytes).unwrap();

    CancelOrder::decode(&bytes).unwrap()
}

pub fn fill(match_id: u64, quantity: u32, leaves: u32) -> Executed {
    Executed {
        order_id: VENUE_ID,
        match_id,
        price: 10_004,
        qty: quantity,
        leaves,
        timestamp: 2_000 + match_id,
        liquidity: Liquidity::Maker,
    }
}

pub fn canceled(quantity: u32, reason: CancelReason) -> Canceled {
    Canceled {
        order_id: VENUE_ID,
        qty: quantity,
        timestamp: 3_000,
        reason,
    }
}

pub fn cancel_rejected() -> CancelRejected {
    CancelRejected {
        order_id: VENUE_ID,
        reason: RejectCode::UnknownOrder,
    }
}
