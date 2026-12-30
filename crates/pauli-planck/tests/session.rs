use std::fs;
use std::num::{NonZeroU16, NonZeroU64};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use pauli_core::venue::{ExecutionEnvironment, ExecutionScope, VenueId};

use pauli_planck::{ClientIds, PlanckError, ReportCheckpoint, ReportCursor};

use planck_wire::{
    CancelReason, Canceled, Executed, Liquidity, LoginAccepted, OrderAccepted, VenueMessage,
};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    ids: ClientIds,
    directory: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();

        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);

        let directory = std::env::temp_dir().join(format!(
            "pauli-planck-session-{}-{now}-{counter}",
            std::process::id(),
        ));

        fs::create_dir(&directory).unwrap();

        let scope = ExecutionScope::new(
            VenueId::Planck,
            ExecutionEnvironment::Paper,
            "planck-dev",
            "paper-account",
            "paper-portfolio",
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

    fn checkpoint(&self, epoch: u64, next: u64) -> ReportCheckpoint {
        ReportCheckpoint::new(
            self.ids.scope().clone(),
            self.ids.client_id(),
            NonZeroU64::new(epoch).unwrap(),
            NonZeroU64::new(next).unwrap(),
        )
        .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn login(next: u64, live_from: u64) -> LoginAccepted {
    LoginAccepted {
        session_id: 7,
        idle_timeout_ms: 3000,
        epoch: 100,
        next_report: next,
        live_from,
        last_client_order_id: 0,
        venue: planck_wire::VenueId {
            history_high: 1,
            history_low: 2,
            generation: 1,
        },
    }
}

fn accepted() -> VenueMessage {
    VenueMessage::OrderAccepted(OrderAccepted {
        client_order_id: 1,
        order_id: 55,
        timestamp: 1_000_000,
    })
}

#[test]
fn clean_first_login_is_accepted() {
    let fixture = Fixture::new();

    let cursor = ReportCursor::from_login(&fixture.ids, None, login(1, 1)).unwrap();

    assert_eq!(cursor.checkpoint().epoch().get(), 100);
    assert_eq!(cursor.checkpoint().next_report().get(), 1);
    assert!(cursor.replay_complete());
}

#[test]
fn missing_checkpoint_cannot_skip_history() {
    let fixture = Fixture::new();

    assert!(matches!(
        ReportCursor::from_login(&fixture.ids, None, login(4, 4),),
        Err(PlanckError::InvalidState(_))
    ));
}

#[test]
fn wrong_session_is_rejected() {
    let fixture = Fixture::new();

    let mut response = login(1, 1);
    response.session_id = 8;

    assert!(matches!(
        ReportCursor::from_login(&fixture.ids, None, response,),
        Err(PlanckError::IdentityMismatch)
    ));
}

#[test]
fn replay_gap_is_rejected() {
    let fixture = Fixture::new();
    let prior = fixture.checkpoint(100, 4);

    assert!(matches!(
        ReportCursor::from_login(&fixture.ids, Some(&prior), login(6, 8),),
        Err(PlanckError::ReplayGap {
            expected: 4,
            received: 6,
        })
    ));
}

#[test]
fn epoch_change_requires_explicit_recovery() {
    let fixture = Fixture::new();
    let prior = fixture.checkpoint(100, 4);

    let mut response = login(1, 3);
    response.epoch = 101;

    assert!(matches!(
        ReportCursor::from_login(&fixture.ids, Some(&prior), response,),
        Err(PlanckError::EpochChanged {
            expected: 100,
            received: 101,
        })
    ));
}

#[test]
fn invalid_replay_boundary_is_rejected() {
    let fixture = Fixture::new();

    assert!(matches!(
        ReportCursor::from_login(&fixture.ids, None, login(5, 4),),
        Err(PlanckError::InvalidState(_))
    ));
}

#[test]
fn venue_high_water_must_not_exceed_local_history() {
    let fixture = Fixture::new();

    let mut response = login(1, 1);
    response.last_client_order_id = 1;

    assert!(matches!(
        ReportCursor::from_login(&fixture.ids, None, response,),
        Err(PlanckError::VenueClientIdAhead { local: 0, venue: 1 })
    ));
}

#[test]
fn replay_counts_acceptance_fill_and_cancel() {
    let fixture = Fixture::new();
    let prior = fixture.checkpoint(100, 4);

    let mut cursor = ReportCursor::from_login(&fixture.ids, Some(&prior), login(4, 7)).unwrap();

    assert!(!cursor.replay_complete());

    let fill = VenueMessage::Executed(Executed {
        liquidity: Liquidity::Maker,
        order_id: 55,
        match_id: 99,
        price: 10_004,
        qty: 4,
        leaves: 6,
        timestamp: 2_000_000,
    });

    let cancel = VenueMessage::Canceled(Canceled {
        reason: CancelReason::UserRequested,
        order_id: 55,
        qty: 6,
        timestamp: 3_000_000,
    });

    let mut sequences = Vec::new();

    for report in [accepted(), fill, cancel] {
        let result = cursor
            .observe(report, |current, message, candidate| {
                assert!(message.is_report());

                let sequence = current.next_report().get();

                assert_eq!(candidate.next_report().get(), sequence + 1);

                sequences.push(sequence);

                // Synthetic persistence result for this test.
                Ok(())
            })
            .unwrap();

        assert_eq!(result, sequences.last().copied());
    }

    assert_eq!(sequences, vec![4, 5, 6]);
    assert_eq!(cursor.checkpoint().next_report().get(), 7);
    assert!(cursor.replay_complete());
}

#[test]
fn heartbeat_does_not_consume_sequence() {
    let fixture = Fixture::new();

    let mut cursor = ReportCursor::from_login(&fixture.ids, None, login(1, 1)).unwrap();

    let result = cursor
        .observe(VenueMessage::Heartbeat, |_, _, _| {
            panic!("heartbeat must not invoke persistence");
        })
        .unwrap();

    assert_eq!(result, None);
    assert_eq!(cursor.checkpoint().next_report().get(), 1);
}

#[test]
fn persistence_failure_blocks_the_cursor() {
    let fixture = Fixture::new();

    let mut cursor = ReportCursor::from_login(&fixture.ids, None, login(1, 1)).unwrap();

    let result = cursor.observe(accepted(), |_, _, _| {
        Err(PlanckError::InvalidState("injected persistence failure"))
    });

    assert!(result.is_err());
    assert!(cursor.is_blocked());
    assert_eq!(cursor.checkpoint().next_report().get(), 1);
    assert!(!cursor.replay_complete());

    assert!(
        cursor
            .observe(accepted(), |_, _, _| {
                panic!("blocked cursor must not persist");
            })
            .is_err()
    );
}

#[test]
fn logout_blocks_further_report_processing() {
    let fixture = Fixture::new();

    let mut cursor = ReportCursor::from_login(&fixture.ids, None, login(1, 1)).unwrap();

    assert_eq!(
        cursor
            .observe(VenueMessage::Logout, |_, _, _| {
                panic!("logout must not consume a report");
            })
            .unwrap(),
        None
    );

    assert!(cursor.is_blocked());
    assert!(!cursor.replay_complete());

    assert!(cursor.observe(accepted(), |_, _, _| Ok(())).is_err());
}

#[test]
fn sequence_overflow_is_fail_closed() {
    let fixture = Fixture::new();
    let prior = fixture.checkpoint(100, u64::MAX);

    let mut cursor =
        ReportCursor::from_login(&fixture.ids, Some(&prior), login(u64::MAX, u64::MAX)).unwrap();

    assert!(matches!(
        cursor.observe(accepted(), |_, _, _| {
            panic!("overflow must not invoke persistence");
        }),
        Err(PlanckError::IdentifierExhausted)
    ));

    assert!(cursor.is_blocked());
    assert_eq!(cursor.checkpoint().next_report().get(), u64::MAX);
}

#[test]
fn resume_request_preserves_session_and_sequence() {
    let fixture = Fixture::new();
    let checkpoint = fixture.checkpoint(100, 42);

    // Fictional token used only for in-memory testing.
    let request = checkpoint.resume_request(12345);

    assert_eq!(request.client_id, 7);
    assert_eq!(request.epoch, 100);
    assert_eq!(request.next_report, 42);
    assert_eq!(request.protocol_version, planck_wire::PROTOCOL_VERSION);
}
