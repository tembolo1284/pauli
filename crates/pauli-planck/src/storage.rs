//! Internal append-only storage for execution report evidence.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;

use fs2::FileExt;
use sha2::{Digest, Sha256};

use crate::PlanckError;

const MAX_BYTES: u64 = 32 * 1024 * 1024;

// One header plus up to 100,000 execution reports.
const MAX_RECORDS: usize = 100_001;

pub(crate) struct JournalStorage {
    file: File,
    length: u64,
    records: usize,
    tail_digest: String,
    poisoned: bool,
}

impl JournalStorage {
    pub(crate) fn create(path: &Path, header: &[u8]) -> Result<Self, PlanckError> {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));

        let directory = File::open(parent)?;

        let (line, digest) = encode_line("", header)?;

        if line.len() as u64 > MAX_BYTES {
            return Err(PlanckError::JournalCapacity);
        }

        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .create_new(true)
            .open(path)?;

        FileExt::try_lock_exclusive(&file)?;

        check_file(path, &file)?;

        file.write_all(&line)?;
        file.sync_all()?;
        directory.sync_all()?;

        Ok(Self {
            file,
            length: line.len() as u64,
            records: 1,
            tail_digest: digest,
            poisoned: false,
        })
    }

    pub(crate) fn recover(path: &Path) -> Result<(Self, Vec<Vec<u8>>), PlanckError> {
        if !fs::symlink_metadata(path)?.file_type().is_file() {
            return Err(PlanckError::CorruptJournal("journal is not a regular file"));
        }

        let mut file = OpenOptions::new().read(true).append(true).open(path)?;

        FileExt::try_lock_exclusive(&file)?;

        check_file(path, &file)?;

        let mut contents = Vec::new();

        Read::take(&mut file, MAX_BYTES + 1).read_to_end(&mut contents)?;

        let length = contents.len() as u64;

        if length > MAX_BYTES {
            return Err(PlanckError::JournalCapacity);
        }

        if contents.is_empty() || !contents.ends_with(b"\n") {
            return Err(PlanckError::CorruptJournal("empty or incomplete journal"));
        }

        let mut records = Vec::new();
        let mut previous = String::new();

        for line in contents[..contents.len() - 1].split(|byte| *byte == b'\n') {
            if records.len() >= MAX_RECORDS {
                return Err(PlanckError::JournalCapacity);
            }

            let (payload, digest) = decode_line(&previous, line)?;

            records.push(payload.to_vec());
            previous = digest;
        }

        let count = records.len();

        Ok((
            Self {
                file,
                length,
                records: count,
                tail_digest: previous,
                poisoned: false,
            },
            records,
        ))
    }

    pub(crate) fn ensure_healthy(&self) -> Result<(), PlanckError> {
        if self.poisoned {
            return Err(PlanckError::JournalPoisoned);
        }

        Ok(())
    }

    pub(crate) fn append(&mut self, payload: &[u8]) -> Result<(), PlanckError> {
        self.ensure_healthy()?;

        if self.records >= MAX_RECORDS {
            return Err(PlanckError::JournalCapacity);
        }

        let (line, digest) = encode_line(&self.tail_digest, payload)?;

        let next_length = self
            .length
            .checked_add(line.len() as u64)
            .ok_or(PlanckError::JournalCapacity)?;

        if next_length > MAX_BYTES {
            return Err(PlanckError::JournalCapacity);
        }

        self.poisoned = true;

        self.file.write_all(&line)?;
        self.file.sync_all()?;

        self.length = next_length;
        self.records += 1;
        self.tail_digest = digest;
        self.poisoned = false;

        Ok(())
    }
}

fn check_file(path: &Path, file: &File) -> Result<(), PlanckError> {
    let opened = file.metadata()?;
    let named = fs::symlink_metadata(path)?;

    if !opened.is_file() || !named.file_type().is_file() {
        return Err(PlanckError::CorruptJournal("journal is not a regular file"));
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;

        if opened.nlink() != 1 || opened.dev() != named.dev() || opened.ino() != named.ino() {
            return Err(PlanckError::CorruptJournal(
                "journal alias or path replacement",
            ));
        }
    }

    Ok(())
}

fn checksum(previous: &str, payload: &[u8]) -> String {
    let mut hash = Sha256::new();

    hash.update(b"pauli-planck-report-journal-v1\n");
    hash.update(previous.as_bytes());
    hash.update(b"\n");
    hash.update(payload);

    format!("{:x}", hash.finalize())
}

fn encode_line(previous: &str, payload: &[u8]) -> Result<(Vec<u8>, String), PlanckError> {
    if payload.is_empty() || payload.contains(&b'\n') {
        return Err(PlanckError::InvalidState("invalid journal record payload"));
    }

    let digest = checksum(previous, payload);

    let mut line = Vec::with_capacity(digest.len() + payload.len() + 2);

    line.extend_from_slice(digest.as_bytes());
    line.push(b' ');
    line.extend_from_slice(payload);
    line.push(b'\n');

    Ok((line, digest))
}

fn decode_line<'a>(previous: &str, line: &'a [u8]) -> Result<(&'a [u8], String), PlanckError> {
    if line.len() <= 65 || line[64] != b' ' {
        return Err(PlanckError::CorruptJournal("invalid journal record format"));
    }

    let payload = &line[65..];

    let expected = checksum(previous, payload);

    if &line[..64] != expected.as_bytes() {
        return Err(PlanckError::CorruptJournal(
            "journal record checksum mismatch",
        ));
    }

    Ok((payload, expected))
}
