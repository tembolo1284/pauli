use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::num::NonZeroU16;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use pauli_core::venue::{ExecutionEnvironment, ExecutionScope, VenueId};

use pauli_planck::{ClientIds, PlanckError, ReportJournal, TcpSession};

use planck_wire::{
    Heartbeat, LoginAccepted, LoginRejectReason, LoginRejected, LoginRequest, Logout, Message,
    OrderAccepted, VenueMessage,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);

const TIMEOUT: Duration = Duration::from_secs(3);

struct Fixture {
    ids: ClientIds,
    directory: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();

        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);

        let directory = std::env::temp_dir().join(format!(
            "pauli-planck-tcp-{}-{time}-{counter}",
            std::process::id(),
        ));

        fs::create_dir(&directory).unwrap();

        let scope = ExecutionScope::new(
            VenueId::Planck,
            ExecutionEnvironment::Paper,
            "planck-test",
            "test-account",
            "test-portfolio",
        )
        .unwrap();

        let ids = ClientIds::create(
            &directory.join("client-ids.journal"),
            scope,
            NonZeroU16::new(7).unwrap(),
        )
        .unwrap();

        Self { ids, directory }
    }

    fn report_path(&self) -> PathBuf {
        self.directory.join("reports.journal")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn spawn_venue<F>(action: F) -> (SocketAddr, JoinHandle<()>)
where
    F: FnOnce(TcpStream) + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();

    let address = listener.local_addr().unwrap();

    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();

        stream.set_read_timeout(Some(TIMEOUT)).unwrap();
        stream.set_write_timeout(Some(TIMEOUT)).unwrap();

        action(stream);
    });

    (address, handle)
}

fn read_login(stream: &mut TcpStream) -> LoginRequest {
    let mut bytes = [0_u8; LoginRequest::SIZE];

    stream.read_exact(&mut bytes).unwrap();

    LoginRequest::decode(&bytes).unwrap()
}

fn login(next: u64, live_from: u64) -> LoginAccepted {
    LoginAccepted {
        session_id: 7,
        idle_timeout_ms: 3000,
        epoch: 100,
        next_report: next,
        live_from,
        last_client_order_id: 0,
    }
}

fn accepted(order_id: u64) -> OrderAccepted {
    OrderAccepted {
        client_order_id: order_id,
        order_id,
        timestamp: 1000,
    }
}

#[test]
fn login_report_heartbeat_and_logout() {
    let fixture = Fixture::new();

    let (address, venue) = spawn_venue(|mut stream| {
        let request = read_login(&mut stream);

        assert_eq!(request.client_id, 7);
        assert_eq!(request.protocol_version, planck_wire::PROTOCOL_VERSION);
        assert_eq!(request.epoch, 0);
        assert_eq!(request.next_report, 0);

        stream.write_all(&login(1, 1).to_bytes()).unwrap();

        let bytes = accepted(55).to_bytes();

        for chunk in bytes.chunks(3) {
            stream.write_all(chunk).unwrap();
        }

        let mut heartbeat = [0_u8; Heartbeat::SIZE];

        stream.read_exact(&mut heartbeat).unwrap();

        Heartbeat::decode(&heartbeat).unwrap();

        stream.write_all(&Logout {}.to_bytes()).unwrap();
    });

    let mut session = TcpSession::connect(address, &fixture.ids, None, 12345, TIMEOUT).unwrap();

    assert_eq!(session.idle_timeout_ms(), 3000);

    let mut journal =
        ReportJournal::create(&fixture.report_path(), &fixture.ids, session.checkpoint()).unwrap();

    let observed = session.receive(&mut journal).unwrap();

    assert_eq!(observed.message, VenueMessage::OrderAccepted(accepted(55)));

    assert_eq!(observed.persistence.unwrap(), Some(1));

    assert_eq!(journal.checkpoint().next_report().get(), 2);

    session.send_heartbeat().unwrap();

    let observed = session.receive(&mut journal).unwrap();

    assert_eq!(observed.message, VenueMessage::Logout);
    assert_eq!(observed.persistence.unwrap(), None);
    assert!(!session.is_open());

    venue.join().unwrap();
}

#[test]
fn rejected_login_is_reported() {
    let fixture = Fixture::new();

    let (address, venue) = spawn_venue(|mut stream| {
        read_login(&mut stream);

        stream
            .write_all(
                &LoginRejected {
                    reason: LoginRejectReason::BadCredentials,
                }
                .to_bytes(),
            )
            .unwrap();
    });

    let result = TcpSession::connect(address, &fixture.ids, None, 12345, TIMEOUT);

    assert!(matches!(
        result,
        Err(PlanckError::LoginRefused(LoginRejectReason::BadCredentials))
    ));

    venue.join().unwrap();
}

#[test]
fn unexpected_session_id_is_rejected() {
    let fixture = Fixture::new();

    let (address, venue) = spawn_venue(|mut stream| {
        read_login(&mut stream);

        let mut response = login(1, 1);

        response.session_id = 8;

        stream.write_all(&response.to_bytes()).unwrap();
    });

    assert!(matches!(
        TcpSession::connect(address, &fixture.ids, None, 12345, TIMEOUT,),
        Err(PlanckError::IdentityMismatch)
    ));

    venue.join().unwrap();
}

#[test]
fn nonlocal_address_is_rejected_before_connecting() {
    let fixture = Fixture::new();

    let address: SocketAddr = "192.0.2.1:1234".parse().unwrap();

    let result = TcpSession::connect(address, &fixture.ids, None, 12345, TIMEOUT);

    assert!(matches!(result, Err(PlanckError::InvalidState(_))));
}

#[test]
fn malformed_frame_closes_session_without_advancing() {
    let fixture = Fixture::new();

    let (address, venue) = spawn_venue(|mut stream| {
        read_login(&mut stream);

        stream.write_all(&login(1, 1).to_bytes()).unwrap();

        stream.write_all(&[255, 255, 0, 0]).unwrap();
    });

    let mut session = TcpSession::connect(address, &fixture.ids, None, 12345, TIMEOUT).unwrap();

    let mut journal =
        ReportJournal::create(&fixture.report_path(), &fixture.ids, session.checkpoint()).unwrap();

    assert!(session.receive(&mut journal).is_err());
    assert!(!session.is_open());

    assert!(journal.reports().is_empty());
    assert_eq!(journal.checkpoint().next_report().get(), 1);

    venue.join().unwrap();
}

#[test]
fn reconnect_uses_recovered_report_checkpoint() {
    let fixture = Fixture::new();

    let (first_address, first_venue) = spawn_venue(|mut stream| {
        read_login(&mut stream);

        stream.write_all(&login(1, 1).to_bytes()).unwrap();

        stream.write_all(&accepted(55).to_bytes()).unwrap();
    });

    {
        let mut session =
            TcpSession::connect(first_address, &fixture.ids, None, 12345, TIMEOUT).unwrap();

        let mut journal =
            ReportJournal::create(&fixture.report_path(), &fixture.ids, session.checkpoint())
                .unwrap();

        let observed = session.receive(&mut journal).unwrap();

        assert_eq!(observed.persistence.unwrap(), Some(1));

        session.close();
    }

    first_venue.join().unwrap();

    let mut journal = ReportJournal::recover(&fixture.report_path(), &fixture.ids).unwrap();

    assert_eq!(journal.checkpoint().next_report().get(), 2);

    let (second_address, second_venue) = spawn_venue(|mut stream| {
        let request = read_login(&mut stream);

        assert_eq!(request.client_id, 7);
        assert_eq!(request.epoch, 100);
        assert_eq!(request.next_report, 2);

        stream.write_all(&login(2, 3).to_bytes()).unwrap();

        stream.write_all(&accepted(56).to_bytes()).unwrap();
    });

    let checkpoint = journal.checkpoint().clone();

    let mut session = TcpSession::connect(
        second_address,
        &fixture.ids,
        Some(&checkpoint),
        12345,
        TIMEOUT,
    )
    .unwrap();

    assert!(!session.replay_complete());

    let observed = session.receive(&mut journal).unwrap();

    assert_eq!(observed.persistence.unwrap(), Some(2));

    assert_eq!(observed.message, VenueMessage::OrderAccepted(accepted(56)));

    assert_eq!(journal.reports().len(), 2);
    assert_eq!(journal.checkpoint().next_report().get(), 3);
    assert!(session.replay_complete());

    session.close();

    second_venue.join().unwrap();
}
