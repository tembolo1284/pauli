use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;
use std::sync::RwLock;
use std::sync::atomic::{AtomicU64, Ordering};

use pauli_core::codec::decode;
use pauli_core::journal::{JournalWriter, read_records};
use pauli_core::replay::ReplayRecord;

// Keep the child process launch out of other tests' close/reopen windows.
// A child can briefly inherit another thread's locked file before exec.
static SPAWN: RwLock<()> = RwLock::new(());

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        loop {
            let number = NEXT_ID.fetch_add(1, Ordering::Relaxed);

            let path =
                std::env::temp_dir().join(format!("pauli-reopen-{}-{number}", std::process::id()));

            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    continue;
                }
                Err(error) => panic!("cannot create test directory: {error}"),
            }
        }
    }

    fn journal(&self) -> PathBuf {
        self.0.join("journal.bin")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn record(sequence: u64) -> ReplayRecord {
    decode(&format!("P1|{sequence}|event|order-1|acknowledged")).unwrap()
}

#[test]
fn reopen_continues_sequence_without_rewriting_history() {
    let _guard = SPAWN.read().unwrap();
    let scratch = Scratch::new();
    let path = scratch.journal();

    {
        let mut writer = JournalWriter::create(&path).unwrap();
        writer.append(&record(1)).unwrap();
    }

    let prefix = fs::read(&path).unwrap();

    {
        let (mut writer, records) = JournalWriter::open_existing(&path, 10).unwrap();

        assert_eq!(records, vec![record(1)]);
        assert_eq!(writer.last_sequence(), 1);

        writer.append(&record(2)).unwrap();
    }

    let bytes = fs::read(&path).unwrap();
    assert!(bytes.starts_with(&prefix));

    assert_eq!(read_records(&path, 10).unwrap(), vec![record(1), record(2)]);
}

#[test]
fn second_writer_is_rejected_until_first_closes() {
    let _guard = SPAWN.read().unwrap();
    let scratch = Scratch::new();
    let path = scratch.journal();

    let writer = JournalWriter::create(&path).unwrap();

    assert!(JournalWriter::open_existing(&path, 10).is_err());

    drop(writer);

    assert!(JournalWriter::open_existing(&path, 10).is_ok());
}

#[test]
fn shared_reader_is_rejected_while_writer_is_active() {
    let _guard = SPAWN.read().unwrap();
    let scratch = Scratch::new();
    let path = scratch.journal();

    let writer = JournalWriter::create(&path).unwrap();

    assert!(read_records(&path, 10).is_err());

    drop(writer);

    assert!(read_records(&path, 10).unwrap().is_empty());
}

#[test]
fn incomplete_tail_is_rejected_without_modification() {
    let _guard = SPAWN.read().unwrap();
    let scratch = Scratch::new();
    let path = scratch.journal();

    {
        let mut writer = JournalWriter::create(&path).unwrap();
        writer.append(&record(1)).unwrap();
    }

    {
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();

        file.write_all(&[0, 0]).unwrap();
        file.sync_all().unwrap();
    }

    let before = fs::read(&path).unwrap();

    assert!(JournalWriter::open_existing(&path, 10).is_err());
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn checksum_failure_blocks_reopening() {
    let _guard = SPAWN.read().unwrap();
    let scratch = Scratch::new();
    let path = scratch.journal();

    {
        let mut writer = JournalWriter::create(&path).unwrap();
        writer.append(&record(1)).unwrap();
    }

    let mut bytes = fs::read(&path).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(&path, &bytes).unwrap();

    assert!(JournalWriter::open_existing(&path, 10).is_err());
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn record_limit_failure_does_not_change_file() {
    let _guard = SPAWN.read().unwrap();
    let scratch = Scratch::new();
    let path = scratch.journal();

    {
        let mut writer = JournalWriter::create(&path).unwrap();
        writer.append(&record(1)).unwrap();
        writer.append(&record(2)).unwrap();
    }

    let before = fs::read(&path).unwrap();

    assert!(JournalWriter::open_existing(&path, 1).is_err());
    assert_eq!(fs::read(&path).unwrap(), before);

    assert!(JournalWriter::open_existing(&path, 2).is_ok());
}

#[test]
fn reopening_missing_file_does_not_create_it() {
    let _guard = SPAWN.read().unwrap();
    let scratch = Scratch::new();
    let path = scratch.journal();

    assert!(JournalWriter::open_existing(&path, 10).is_err());
    assert!(!path.exists());
}

#[test]
fn lock_is_visible_to_another_process() {
    let _guard = SPAWN.write().unwrap();
    let scratch = Scratch::new();
    let path = scratch.journal();

    let writer = JournalWriter::create(&path).unwrap();

    let output = Command::new(std::env::current_exe().unwrap())
        .arg("--exact")
        .arg("subprocess_lock_probe")
        .arg("--nocapture")
        .env("PAULI_TEST_LOCK_PATH", &path)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "child failed:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    drop(writer);
}

#[test]
fn subprocess_lock_probe() {
    let Some(path) = std::env::var_os("PAULI_TEST_LOCK_PATH") else {
        return;
    };

    assert!(JournalWriter::open_existing(path, 10).is_err());
}
