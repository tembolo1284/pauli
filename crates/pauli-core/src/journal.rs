//! Append-only disk journal with cooperative file locking.
//!
//! Writers hold an exclusive lock for their lifetime.
//! Readers acquire a shared lock while scanning.
//!
//! Existing journals must pass complete structural validation before
//! they can be reopened for append.
//!
//! Incomplete or corrupt records are rejected without repair.

use std::error::Error;
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;

use fs2::FileExt;

use crate::codec::{MAX_RECORD_BYTES, decode, encode};
use crate::replay::ReplayRecord;

const MAGIC: &[u8; 8] = b"PAULIJ1\n";

#[derive(Debug)]
pub enum JournalError {
    Io(io::Error),
    LockUnavailable(io::Error),
    Invalid(String),
    WriterPoisoned,
}

impl fmt::Display for JournalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "journal I/O error: {error}"),
            Self::LockUnavailable(error) => {
                write!(f, "journal lock unavailable: {error}")
            }
            Self::Invalid(message) => {
                write!(f, "invalid journal: {message}")
            }
            Self::WriterPoisoned => {
                write!(f, "journal writer is unavailable after an I/O failure")
            }
        }
    }
}

impl Error for JournalError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io(error) | Self::LockUnavailable(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for JournalError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Single owner of a locked journal file.
///
/// Closing the file releases its lock.
///
/// Successful append means write_all and sync_all both succeeded.
/// An I/O error during append poisons the writer.
#[derive(Debug)]
pub struct JournalWriter {
    file: File,
    last_sequence: u64,
    poisoned: bool,
}

impl JournalWriter {
    pub fn create(path: impl AsRef<Path>) -> Result<Self, JournalError> {
        let path = path.as_ref();

        let mut options = OpenOptions::new();
        options.read(true).append(true).create_new(true);

        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }

        let mut file = options.open(path)?;

        FileExt::try_lock_exclusive(&file).map_err(JournalError::LockUnavailable)?;

        file.write_all(MAGIC)?;
        file.sync_all()?;
        sync_parent(path)?;

        Ok(Self {
            file,
            last_sequence: 0,
            poisoned: false,
        })
    }

    /// Locks, scans and re-synchronizes an existing journal.
    ///
    /// Returns its validated records while retaining the exclusive
    /// lock in the writer.
    ///
    /// This validates framing and sequencing. Lifecycle validation
    /// belongs to the coordinator.
    pub fn open_existing(
        path: impl AsRef<Path>,
        max_records: usize,
    ) -> Result<(Self, Vec<ReplayRecord>), JournalError> {
        let mut file = OpenOptions::new().read(true).append(true).open(path)?;

        FileExt::try_lock_exclusive(&file).map_err(JournalError::LockUnavailable)?;

        let records = scan_records(&mut file, max_records)?;

        let last_sequence = records.last().map_or(0, ReplayRecord::sequence);

        // A complete frame may exist after an earlier ambiguous sync
        // outcome. Re-synchronize before accepting further appends.
        file.sync_all()?;

        Ok((
            Self {
                file,
                last_sequence,
                poisoned: false,
            },
            records,
        ))
    }

    pub fn last_sequence(&self) -> u64 {
        self.last_sequence
    }

    pub fn is_poisoned(&self) -> bool {
        self.poisoned
    }

    pub fn append(&mut self, record: &ReplayRecord) -> Result<(), JournalError> {
        if self.poisoned {
            return Err(JournalError::WriterPoisoned);
        }

        let expected = self
            .last_sequence
            .checked_add(1)
            .ok_or_else(|| JournalError::Invalid("sequence overflow".to_owned()))?;

        if record.sequence() != expected {
            return Err(JournalError::Invalid(format!(
                "expected sequence {expected}, received {}",
                record.sequence()
            )));
        }

        let payload = encode(record).map_err(|error| JournalError::Invalid(error.to_string()))?;

        let length = u32::try_from(payload.len())
            .map_err(|_| JournalError::Invalid("payload length overflow".to_owned()))?;

        let mut frame = Vec::with_capacity(8 + payload.len());
        frame.extend_from_slice(&length.to_be_bytes());
        frame.extend_from_slice(&crc32(payload.as_bytes()).to_be_bytes());
        frame.extend_from_slice(payload.as_bytes());

        if let Err(error) = self
            .file
            .write_all(&frame)
            .and_then(|()| self.file.sync_all())
        {
            self.poisoned = true;
            return Err(JournalError::Io(error));
        }

        self.last_sequence = record.sequence();
        Ok(())
    }
}

/// Acquires a shared lock and reads a complete journal.
///
/// Returns immediately with a lock error if an exclusive writer holds
/// the file. It never reads through an active cooperative writer.
pub fn read_records(
    path: impl AsRef<Path>,
    max_records: usize,
) -> Result<Vec<ReplayRecord>, JournalError> {
    let mut file = File::open(path)?;

    FileExt::try_lock_shared(&file).map_err(JournalError::LockUnavailable)?;

    scan_records(&mut file, max_records)
}

fn scan_records(file: &mut File, max_records: usize) -> Result<Vec<ReplayRecord>, JournalError> {
    let mut magic = [0_u8; MAGIC.len()];
    file.read_exact(&mut magic)?;

    if &magic != MAGIC {
        return Err(JournalError::Invalid("unsupported file header".to_owned()));
    }

    let mut records = Vec::new();
    let mut previous = 0_u64;

    loop {
        let mut header = [0_u8; 8];

        loop {
            match file.read(&mut header[..1]) {
                Ok(0) => return Ok(records),
                Ok(_) => break,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {
                    continue;
                }
                Err(error) => return Err(JournalError::Io(error)),
            }
        }

        if records.len() >= max_records {
            return Err(JournalError::Invalid(
                "recovery record limit exceeded".to_owned(),
            ));
        }

        file.read_exact(&mut header[1..])?;

        let length = u32::from_be_bytes(header[..4].try_into().expect("four-byte length"));

        let expected_crc = u32::from_be_bytes(header[4..].try_into().expect("four-byte checksum"));

        let length = usize::try_from(length)
            .map_err(|_| JournalError::Invalid("unsupported frame length".to_owned()))?;

        if length == 0 || length > MAX_RECORD_BYTES {
            return Err(JournalError::Invalid(
                "frame length is outside permitted bounds".to_owned(),
            ));
        }

        let mut payload = vec![0_u8; length];
        file.read_exact(&mut payload)?;

        if crc32(&payload) != expected_crc {
            return Err(JournalError::Invalid("frame checksum mismatch".to_owned()));
        }

        let line = std::str::from_utf8(&payload)
            .map_err(|_| JournalError::Invalid("payload is not UTF-8".to_owned()))?;

        let record = decode(line).map_err(|error| JournalError::Invalid(error.to_string()))?;

        let expected = previous
            .checked_add(1)
            .ok_or_else(|| JournalError::Invalid("sequence overflow".to_owned()))?;

        if record.sequence() != expected {
            return Err(JournalError::Invalid(format!(
                "expected sequence {expected}, received {}",
                record.sequence()
            )));
        }

        previous = record.sequence();
        records.push(record);
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;

    for &byte in bytes {
        crc ^= u32::from(byte);

        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }

    !crc
}

#[cfg(unix)]
fn sync_parent(path: &Path) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    File::open(parent)?.sync_all()
}

#[cfg(not(unix))]
fn sync_parent(_path: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::crc32;

    #[test]
    fn crc32_matches_standard_check_vector() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }
}
