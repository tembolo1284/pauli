use std::fs;
use std::num::{NonZeroU16, NonZeroU64};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use pauli_core::venue::{ExecutionEnvironment, ExecutionScope, VenueId};

use pauli_planck::{ClientIds, PlanckError, ReportCheckpoint, ReportCursor, ReportJournal};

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
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();

        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);

        let directory = std::env::temp_dir().join(format!(
            "pauli-report-journal-{}-{time}-{counter}",
            std::process::id(),
        ));

        fs::create_dir(&directory).unwrap();

        let ids = ClientIds::create(
            &directory.join("client-ids.journal"),
            scope(),
            NonZeroU16::new(7).unwrap(),
        )
        .unwrap();

        Self { ids, directory }
    }

    fn journal_path(&self) -> PathBuf {
        self.directory.join("reports.journal")
    }

    fn checkpoint(&self, next: u64) -> ReportCheckpoint {
        ReportCheckpoint::new(
            self.ids.scope().clone(),
            self.ids.client_id(),
            NonZeroU64::new(100).unwrap(),
            NonZeroU64::new(next).unwrap(),
        )
        .unwrap()
    }

    fn journal(&self) -> ReportJournal {
        ReportJournal::create(&self.journal_path(), &self.ids, &self.checkpoint(1)).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn scope() -> ExecutionScope {
    ExecutionScope::new(
        VenueId::Planck,
        ExecutionEnvironment::Paper,
        "planck-dev",
        "paper-account",
        "paper-portfolio",
    )
    .unwrap()
}

fn reports() -> [VenueMessage; 3] {
    [
        VenueMessage::OrderAccepted(OrderAccepted {
            client_order_id: 1,
            order_id: 55,
            timestamp: 1000,
        }),
        VenueMessage::Executed(Executed {
            liquidity: Liquidity::Maker,
            order_id: 55,
            match_id: 99,
            price: 10_004,
            qty: 4,
            leaves: 6,
            timestamp: 2000,
        }),
        VenueMessage::Canceled(Canceled {
            reason: CancelReason::UserRequested,
            order_id: 55,
            qty: 6,
            timestamp: 3000,
        }),
    ]
}

fn login() -> LoginAccepted {
    LoginAccepted {
        session_id: 7,
        idle_timeout_ms: 3000,
        epoch: 100,
        next_report: 1,
        live_from: 1,
        last_client_order_id: 0,
        venue: planck_wire::VenueId {
            history_high: 1,
            history_low: 2,
            generation: 1,
        },
    }
}

#[test]
fn journal_recovers_reports_and_next_sequence() {
    let fixture = Fixture::new();

    let mut journal = fixture.journal();

    let mut cursor = ReportCursor::from_login(&fixture.ids, None, login()).unwrap();

    for message in reports() {
        cursor
            .observe(message, |current, report, next| {
                journal.append(current, report, next)
            })
            .unwrap();
    }

    assert_eq!(journal.reports().len(), 3);

    assert_eq!(journal.checkpoint().next_report().get(), 4);

    assert_eq!(cursor.checkpoint(), journal.checkpoint());

    drop(journal);

    let recovered = ReportJournal::recover(&fixture.journal_path(), &fixture.ids).unwrap();

    assert_eq!(recovered.checkpoint().next_report().get(), 4);

    for (index, message) in reports().into_iter().enumerate() {
        assert_eq!(recovered.reports()[index].sequence, index as u64 + 1);

        assert_eq!(recovered.reports()[index].message, message);
    }
}

#[test]
fn stale_checkpoint_cannot_append_again() {
    let fixture = Fixture::new();

    let mut journal = fixture.journal();

    let current = fixture.checkpoint(1);
    let next = fixture.checkpoint(2);

    journal.append(&current, &reports()[0], &next).unwrap();

    assert!(matches!(
        journal.append(&current, &reports()[0], &next),
        Err(PlanckError::IdentityMismatch)
    ));

    assert_eq!(journal.reports().len(), 1);
    assert_eq!(journal.checkpoint(), &next);
}

#[test]
fn invalid_checkpoint_transition_is_rejected() {
    let fixture = Fixture::new();

    let mut journal = fixture.journal();

    assert!(
        journal
            .append(
                &fixture.checkpoint(1),
                &reports()[0],
                &fixture.checkpoint(3),
            )
            .is_err()
    );

    assert!(journal.reports().is_empty());

    assert_eq!(journal.checkpoint().next_report().get(), 1);
}

#[test]
fn control_message_cannot_enter_report_journal() {
    let fixture = Fixture::new();

    let mut journal = fixture.journal();

    assert!(
        journal
            .append(
                &fixture.checkpoint(1),
                &VenueMessage::Heartbeat,
                &fixture.checkpoint(2),
            )
            .is_err()
    );

    assert!(journal.reports().is_empty());
}

#[test]
fn new_journal_cannot_skip_history() {
    let fixture = Fixture::new();

    assert!(
        ReportJournal::create(
            &fixture.journal_path(),
            &fixture.ids,
            &fixture.checkpoint(5),
        )
        .is_err()
    );

    assert!(!fixture.journal_path().exists());
}

#[test]
fn second_writer_is_rejected() {
    let fixture = Fixture::new();

    let journal = fixture.journal();

    assert!(ReportJournal::recover(&fixture.journal_path(), &fixture.ids,).is_err());

    drop(journal);

    assert!(ReportJournal::recover(&fixture.journal_path(), &fixture.ids,).is_ok());
}

#[test]
fn incorrect_session_cannot_recover_journal() {
    let fixture = Fixture::new();

    let journal = fixture.journal();

    drop(journal);

    let other_ids = ClientIds::create(
        &fixture.directory.join("other-client.journal"),
        scope(),
        NonZeroU16::new(8).unwrap(),
    )
    .unwrap();

    assert!(matches!(
        ReportJournal::recover(&fixture.journal_path(), &other_ids,),
        Err(PlanckError::IdentityMismatch)
    ));
}

#[test]
fn report_tampering_is_detected() {
    let fixture = Fixture::new();

    let mut journal = fixture.journal();

    journal
        .append(
            &fixture.checkpoint(1),
            &reports()[0],
            &fixture.checkpoint(2),
        )
        .unwrap();

    drop(journal);

    let path = fixture.journal_path();

    let mut bytes = fs::read(&path).unwrap();

    let index = bytes.len() - 2;

    bytes[index] = if bytes[index] == b'0' { b'1' } else { b'0' };

    fs::write(&path, &bytes).unwrap();

    assert!(matches!(
        ReportJournal::recover(&path, &fixture.ids),
        Err(PlanckError::CorruptJournal(_))
    ));

    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn incomplete_final_record_is_not_repaired() {
    let fixture = Fixture::new();

    let journal = fixture.journal();

    drop(journal);

    let path = fixture.journal_path();

    let mut bytes = fs::read(&path).unwrap();

    bytes.extend_from_slice(b"partial-record");

    fs::write(&path, &bytes).unwrap();

    assert!(matches!(
        ReportJournal::recover(&path, &fixture.ids),
        Err(PlanckError::CorruptJournal(_))
    ));

    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn missing_journal_is_not_created_by_recovery() {
    let fixture = Fixture::new();

    let path = fixture.journal_path();

    assert!(ReportJournal::recover(&path, &fixture.ids).is_err());

    assert!(!path.exists());
}
