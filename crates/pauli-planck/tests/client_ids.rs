use std::fs;
use std::io::Write;
use std::num::NonZeroU16;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use pauli_core::ClientOrderId;
use pauli_core::venue::{ExecutionEnvironment, ExecutionScope, ScopedClientOrderId, VenueId};

use pauli_planck::{ClientIds, PlanckError};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();

        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);

        let path = std::env::temp_dir().join(format!(
            "pauli-planck-ids-{}-{now}-{counter}",
            std::process::id(),
        ));

        fs::create_dir(&path).unwrap();

        Self(path)
    }

    fn journal(&self) -> PathBuf {
        self.0.join("client-ids.journal")
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn scope(account: &str) -> ExecutionScope {
    ExecutionScope::new(
        VenueId::Planck,
        ExecutionEnvironment::Paper,
        "planck-dev",
        account,
        "portfolio-1",
    )
    .unwrap()
}

fn client() -> NonZeroU16 {
    NonZeroU16::new(7).unwrap()
}

fn key(account: &str, id: &str) -> ScopedClientOrderId {
    ScopedClientOrderId::new(scope(account), ClientOrderId::new(id).unwrap())
}

#[test]
fn allocation_is_durable_and_idempotent() {
    let directory = TestDirectory::new();
    let path = directory.journal();

    let first = key("account-1", "order-001");
    let second = key("account-1", "order-002");
    let third = key("account-1", "order-003");

    {
        let mut ids = ClientIds::create(&path, scope("account-1"), client()).unwrap();

        assert_eq!(ids.allocate(&first).unwrap().get(), 1);
        assert_eq!(ids.allocate(&first).unwrap().get(), 1);
        assert_eq!(ids.allocate(&second).unwrap().get(), 2);

        assert_eq!(ids.len(), 2);
        assert_eq!(ids.high_water(), 2);
    }

    {
        let mut ids = ClientIds::recover(&path, scope("account-1"), client()).unwrap();

        assert_eq!(ids.lookup(&first).unwrap().unwrap().get(), 1);

        assert_eq!(ids.allocate(&second).unwrap().get(), 2);
        assert_eq!(ids.allocate(&third).unwrap().get(), 3);

        assert_eq!(ids.high_water(), 3);
    }
}

#[test]
fn journal_cannot_be_recreated() {
    let directory = TestDirectory::new();
    let path = directory.journal();

    let ids = ClientIds::create(&path, scope("account-1"), client()).unwrap();

    drop(ids);

    assert!(ClientIds::create(&path, scope("account-1"), client(),).is_err());
}

#[test]
fn wrong_identity_is_rejected() {
    let directory = TestDirectory::new();
    let path = directory.journal();

    let mut ids = ClientIds::create(&path, scope("account-1"), client()).unwrap();

    assert!(matches!(
        ids.allocate(&key("account-2", "order-001")),
        Err(PlanckError::IdentityMismatch)
    ));

    assert_eq!(ids.high_water(), 0);

    drop(ids);

    assert!(matches!(
        ClientIds::recover(&path, scope("account-2"), client(),),
        Err(PlanckError::IdentityMismatch)
    ));

    assert!(matches!(
        ClientIds::recover(&path, scope("account-1"), NonZeroU16::new(8).unwrap(),),
        Err(PlanckError::IdentityMismatch)
    ));
}

#[test]
fn exclusive_writer_is_enforced() {
    let directory = TestDirectory::new();
    let path = directory.journal();

    let ids = ClientIds::create(&path, scope("account-1"), client()).unwrap();

    assert!(ClientIds::recover(&path, scope("account-1"), client(),).is_err());

    drop(ids);

    assert!(ClientIds::recover(&path, scope("account-1"), client(),).is_ok());
}

#[test]
fn venue_ahead_of_local_history_is_rejected() {
    let directory = TestDirectory::new();
    let path = directory.journal();

    let mut ids = ClientIds::create(&path, scope("account-1"), client()).unwrap();

    ids.allocate(&key("account-1", "order-001")).unwrap();

    assert!(ids.check_venue_high_water(0).is_ok());
    assert!(ids.check_venue_high_water(1).is_ok());

    assert!(matches!(
        ids.check_venue_high_water(2),
        Err(PlanckError::VenueClientIdAhead { local: 1, venue: 2 })
    ));

    assert_eq!(ids.high_water(), 1);
}

#[test]
fn corruption_is_detected() {
    let directory = TestDirectory::new();
    let path = directory.journal();

    let mut ids = ClientIds::create(&path, scope("account-1"), client()).unwrap();

    ids.allocate(&key("account-1", "order-001")).unwrap();

    drop(ids);

    let mut bytes = fs::read(&path).unwrap();

    bytes[0] = if bytes[0] == b'0' { b'1' } else { b'0' };

    fs::write(&path, &bytes).unwrap();

    assert!(matches!(
        ClientIds::recover(&path, scope("account-1"), client(),),
        Err(PlanckError::CorruptJournal(_))
    ));

    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn truncated_tail_is_not_repaired() {
    let directory = TestDirectory::new();
    let path = directory.journal();

    let ids = ClientIds::create(&path, scope("account-1"), client()).unwrap();

    drop(ids);

    let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();

    file.write_all(b"unfinished-record").unwrap();
    file.sync_all().unwrap();

    drop(file);

    let before = fs::read(&path).unwrap();

    assert!(matches!(
        ClientIds::recover(&path, scope("account-1"), client(),),
        Err(PlanckError::CorruptJournal(_))
    ));

    assert_eq!(fs::read(&path).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn aliased_journals_are_rejected() {
    use std::os::unix::fs::symlink;

    let directory = TestDirectory::new();
    let path = directory.journal();

    let ids = ClientIds::create(&path, scope("account-1"), client()).unwrap();

    drop(ids);

    let symbolic = directory.0.join("symbolic");
    symlink(&path, &symbolic).unwrap();

    assert!(ClientIds::recover(&symbolic, scope("account-1"), client(),).is_err());

    let hard = directory.0.join("hard");
    fs::hard_link(&path, &hard).unwrap();

    assert!(ClientIds::recover(&path, scope("account-1"), client(),).is_err());
}
