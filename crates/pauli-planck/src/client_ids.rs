//! Durable mapping from scoped Pauli client order IDs to
//! monotonically increasing Planck client order IDs.
//!
//! Allocation is NOT an execution claim or authorization.
//!
//! Use one journal per configured Planck instance and client
//! session. Never recreate a lost journal to resume trading.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::num::{NonZeroU16, NonZeroU64};
use std::path::Path;

use fs2::FileExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use pauli_core::ClientOrderId;
use planck_wire::{Following, LoginAccepted, LoginRequest, VenueId as WireVenueId, Verdict};

use crate::ReportCheckpoint;
use pauli_core::venue::{ExecutionEnvironment, ExecutionScope, ScopedClientOrderId};

use crate::{PlanckError, validate_scope};

const FORMAT_VERSION: u32 = 1;
const MAX_BYTES: u64 = 16 * 1024 * 1024;
const MAX_ALLOCATIONS: usize = 100_000;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    version: u32,
    environment: String,
    instance_id: String,
    account_id: String,
    portfolio_id: String,
    client_id: u16,
}

impl Header {
    fn new(scope: &ExecutionScope, client_id: NonZeroU16) -> Result<Self, PlanckError> {
        validate_scope(scope)?;

        let environment = match scope.environment() {
            ExecutionEnvironment::Paper => "paper",
            ExecutionEnvironment::OfflineSimulation => "simulation",
            _ => return Err(PlanckError::InvalidScope),
        };

        Ok(Self {
            version: FORMAT_VERSION,
            environment: environment.to_owned(),
            instance_id: scope.instance_id().to_string(),
            account_id: scope.account_id().to_string(),
            portfolio_id: scope.portfolio_id().to_string(),
            client_id: client_id.get(),
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Allocation {
    internal_id: String,
    wire_id: u64,
}

/// The old header and allocation records remain readable. A v4 reader
/// refuses the new record rather than silently dropping the venue floor.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VenueFloor {
    history_high: u64,
    history_low: u64,
    generation: u64,
    epoch: u64,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum JournalEntry {
    Allocation(Allocation),
    Floor(VenueFloor),
}

#[derive(Debug)]
struct Tail {
    file: File,
    last_digest: String,
    length: u64,
    poisoned: bool,
    following: Following,
}

#[derive(Debug)]
pub struct ClientIds {
    tail: RefCell<Tail>,
    scope: ExecutionScope,
    client_id: NonZeroU16,
    mappings: BTreeMap<ClientOrderId, NonZeroU64>,
    high_water: u64,
}

impl ClientIds {
    /// Create a completely new journal.
    ///
    /// The parent directory must already exist. An existing
    /// journal is never overwritten.
    pub fn create(
        path: &Path,
        scope: ExecutionScope,
        client_id: NonZeroU16,
    ) -> Result<Self, PlanckError> {
        let header = Header::new(&scope, client_id)?;
        let following = initial_following(&scope)?;

        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));

        // Open the directory before creating the journal.
        // Directory synchronization is intended for Unix.
        let directory = File::open(parent)?;

        let mut file = OpenOptions::new()
            .read(true)
            .append(true)
            .create_new(true)
            .open(path)?;

        FileExt::try_lock_exclusive(&file)?;
        check_file(path, &file)?;

        let payload = serde_json::to_vec(&header)?;
        let (line, digest) = encode_line("", &payload);

        file.write_all(&line)?;
        file.sync_all()?;
        directory.sync_all()?;

        Ok(Self {
            tail: RefCell::new(Tail {
                file,
                last_digest: digest,
                length: line.len() as u64,
                poisoned: false,
                following,
            }),
            scope,
            client_id,
            mappings: BTreeMap::new(),
            high_water: 0,
        })
    }

    /// Recover an existing journal without repairing,
    /// truncating or modifying its contents.
    pub fn recover(
        path: &Path,
        scope: ExecutionScope,
        client_id: NonZeroU16,
    ) -> Result<Self, PlanckError> {
        let expected = Header::new(&scope, client_id)?;

        let metadata = fs::symlink_metadata(path)?;

        if !metadata.file_type().is_file() {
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
            return Err(PlanckError::CorruptJournal("empty or truncated journal"));
        }

        let mut lines = contents[..contents.len() - 1].split(|byte| *byte == b'\n');

        let header_line = lines
            .next()
            .ok_or(PlanckError::CorruptJournal("missing header"))?;

        let (header_payload, mut last_digest) = decode_line("", header_line)?;

        let header: Header = serde_json::from_slice(header_payload)?;

        if header != expected {
            return Err(PlanckError::IdentityMismatch);
        }

        let mut mappings = BTreeMap::new();
        let mut high_water = 0_u64;
        let mut following = initial_following(&scope)?;

        for line in lines {
            let (payload, digest) = decode_line(&last_digest, line)?;

            let entry: JournalEntry = serde_json::from_slice(payload)?;
            let allocation = match entry {
                JournalEntry::Allocation(allocation) => allocation,
                JournalEntry::Floor(floor) => {
                    let venue = WireVenueId {
                        history_high: floor.history_high,
                        history_low: floor.history_low,
                        generation: floor.generation,
                    };
                    let candidate = checked_floor(following, venue, floor.epoch)?;
                    if candidate == following || (!following.started && high_water != 0) {
                        return Err(PlanckError::CorruptJournal(
                            "invalid venue floor transition",
                        ));
                    }
                    following = candidate;
                    last_digest = digest;
                    continue;
                }
            };

            if mappings.len() >= MAX_ALLOCATIONS {
                return Err(PlanckError::JournalCapacity);
            }

            let expected_id = high_water
                .checked_add(1)
                .ok_or(PlanckError::IdentifierExhausted)?;

            if allocation.wire_id != expected_id {
                return Err(PlanckError::CorruptJournal(
                    "noncontiguous numeric client ID",
                ));
            }

            let internal_id = ClientOrderId::new(allocation.internal_id)
                .map_err(|_| PlanckError::CorruptJournal("invalid internal client order ID"))?;

            let numeric_id = NonZeroU64::new(allocation.wire_id)
                .ok_or(PlanckError::CorruptJournal("zero numeric client order ID"))?;

            if mappings.insert(internal_id, numeric_id).is_some() {
                return Err(PlanckError::CorruptJournal(
                    "duplicate internal client order ID",
                ));
            }

            high_water = allocation.wire_id;
            last_digest = digest;
        }

        Ok(Self {
            tail: RefCell::new(Tail {
                file,
                last_digest,
                length,
                poisoned: false,
                following,
            }),
            scope,
            client_id,
            mappings,
            high_water,
        })
    }

    pub fn scope(&self) -> &ExecutionScope {
        &self.scope
    }

    pub fn client_id(&self) -> NonZeroU16 {
        self.client_id
    }

    pub fn high_water(&self) -> u64 {
        self.high_water
    }

    pub fn len(&self) -> usize {
        self.mappings.len()
    }

    pub fn is_empty(&self) -> bool {
        self.mappings.is_empty()
    }

    pub fn lookup(&self, key: &ScopedClientOrderId) -> Result<Option<NonZeroU64>, PlanckError> {
        self.ensure_healthy()?;

        if key.scope() != &self.scope {
            return Err(PlanckError::IdentityMismatch);
        }

        Ok(self.mappings.get(key.client_order_id()).copied())
    }

    /// Idempotently obtain a numeric ID.
    ///
    /// Returning an existing ID does not permit another send.
    /// The execution layer must independently enforce its
    /// durable one-send claim.
    pub fn allocate(&mut self, key: &ScopedClientOrderId) -> Result<NonZeroU64, PlanckError> {
        if let Some(existing) = self.lookup(key)? {
            return Ok(existing);
        }

        if self.mappings.len() >= MAX_ALLOCATIONS {
            return Err(PlanckError::JournalCapacity);
        }

        let next = self
            .high_water
            .checked_add(1)
            .and_then(NonZeroU64::new)
            .ok_or(PlanckError::IdentifierExhausted)?;

        let allocation = Allocation {
            internal_id: key.client_order_id().as_str().to_owned(),
            wire_id: next.get(),
        };

        self.append(&serde_json::to_vec(&allocation)?)?;

        self.mappings.insert(key.client_order_id().clone(), next);
        self.high_water = next.get();

        Ok(next)
    }

    /// A venue ahead of our durable allocation history
    /// indicates missing local evidence or another writer.
    ///
    /// The opposite relationship is not proof that an
    /// allocated order was never submitted.
    pub fn check_venue_high_water(&self, venue: u64) -> Result<(), PlanckError> {
        self.ensure_healthy()?;

        if venue > self.high_water {
            return Err(PlanckError::VenueClientIdAhead {
                local: self.high_water,
                venue,
            });
        }

        Ok(())
    }

    /// Snapshot of the durable managed identity; not execution authority.
    pub fn following(&self) -> Result<Following, PlanckError> {
        self.ensure_healthy()?;
        Ok(self.tail.borrow().following)
    }

    pub(crate) fn login_request(
        &self,
        prior: Option<&ReportCheckpoint>,
        token: u64,
    ) -> Result<LoginRequest, PlanckError> {
        let floor = self.following()?;
        if !floor.started && (prior.is_some() || !self.is_empty()) {
            return Err(PlanckError::InvalidState(
                "legacy execution state has no verified v5 venue floor",
            ));
        }
        let id = u32::from(self.client_id.get());
        if let Some(cp) = prior {
            if cp.scope() != self.scope() || cp.client_id() != self.client_id() {
                return Err(PlanckError::IdentityMismatch);
            }
            let next = if cp.epoch().get() == floor.epoch {
                cp.next_report().get()
            } else {
                1
            };
            Ok(LoginRequest::resuming(id, token, floor.epoch, next).expecting(floor.venue))
        } else if floor.started {
            Ok(LoginRequest::resuming(id, token, floor.epoch, 1).expecting(floor.venue))
        } else {
            Ok(LoginRequest::fresh(id, token).expecting(floor.venue))
        }
    }

    /// Persist a valid observation before the socket can be used for reports
    /// or writes, including a newer generation that needs reconciliation.
    pub(crate) fn observe_login(&self, login: LoginAccepted) -> Result<Following, PlanckError> {
        if login.session_id != self.client_id.get() {
            return Err(PlanckError::IdentityMismatch);
        }
        if login.next_report == 0 || login.live_from < login.next_report {
            return Err(PlanckError::InvalidState("invalid login replay boundary"));
        }
        let floor = self.following()?;
        let candidate = checked_floor(floor, login.venue, login.epoch)?;
        if !floor.started && !self.is_empty() {
            return Err(PlanckError::InvalidState("missing durable venue floor"));
        }
        if candidate != floor {
            let record = VenueFloor {
                history_high: candidate.venue.history_high,
                history_low: candidate.venue.history_low,
                generation: candidate.venue.generation,
                epoch: candidate.epoch,
            };
            self.append(&serde_json::to_vec(&record)?)?;
            self.tail.borrow_mut().following = candidate;
        }
        Ok(candidate)
    }

    fn append(&self, payload: &[u8]) -> Result<(), PlanckError> {
        self.ensure_healthy()?;
        let mut tail = self.tail.borrow_mut();
        let (line, digest) = encode_line(&tail.last_digest, payload);
        let length = tail
            .length
            .checked_add(line.len() as u64)
            .ok_or(PlanckError::JournalCapacity)?;
        if length > MAX_BYTES {
            return Err(PlanckError::JournalCapacity);
        }
        if tail.file.metadata()?.len() != tail.length {
            tail.poisoned = true;
            return Err(PlanckError::CorruptJournal("external journal modification"));
        }
        tail.poisoned = true;
        tail.file.write_all(&line)?;
        tail.file.sync_all()?;
        tail.length = length;
        tail.last_digest = digest;
        tail.poisoned = false;
        Ok(())
    }

    fn ensure_healthy(&self) -> Result<(), PlanckError> {
        if self.tail.borrow().poisoned {
            return Err(PlanckError::JournalPoisoned);
        }

        Ok(())
    }
}

fn initial_following(scope: &ExecutionScope) -> Result<Following, PlanckError> {
    // Managed Gate 3/4 scopes already carry the independently configured
    // history. Other local paper scopes pin their first accepted start.
    let Some(history) = scope.instance_id().strip_prefix("managed-v1-") else {
        return Ok(Following::default());
    };
    if history.len() != 32
        || !history
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err(PlanckError::IdentityMismatch);
    }
    let value = u128::from_str_radix(history, 16).map_err(|_| PlanckError::IdentityMismatch)?;
    if value == 0 {
        return Err(PlanckError::IdentityMismatch);
    }
    Ok(Following::expecting(WireVenueId {
        history_high: (value >> 64) as u64,
        history_low: value as u64,
        generation: 0,
    }))
}

// Identity agreement is delegated to Planck's canonical implementation.
// A managed execution login must identify a real start, not a configured
// history at generation zero or an epochless/unmanaged observation.
fn checked_floor(
    mut floor: Following,
    venue: WireVenueId,
    epoch: u64,
) -> Result<Following, PlanckError> {
    if epoch == 0 || !venue.well_formed() || (venue.managed() && venue.generation == 0) {
        return Err(PlanckError::InvalidState("invalid venue start identity"));
    }
    let previous = floor;
    let verdict = floor.take(&venue, epoch);
    if !verdict.accepted() {
        return Err(PlanckError::VenueRefused(verdict));
    }
    if verdict == Verdict::Newer && previous.epoch == epoch {
        return Err(PlanckError::InvalidState("new generation reused an epoch"));
    }
    Ok(floor)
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
                "journal path alias or replacement",
            ));
        }
    }

    Ok(())
}

fn checksum(previous: &str, payload: &[u8]) -> String {
    let mut hash = Sha256::new();

    hash.update(b"pauli-planck-client-ids-v1\n");
    hash.update(previous.as_bytes());
    hash.update(b"\n");
    hash.update(payload);

    format!("{:x}", hash.finalize())
}

fn encode_line(previous: &str, payload: &[u8]) -> (Vec<u8>, String) {
    let digest = checksum(previous, payload);

    let mut result = Vec::with_capacity(digest.len() + payload.len() + 2);

    result.extend_from_slice(digest.as_bytes());
    result.push(b' ');
    result.extend_from_slice(payload);
    result.push(b'\n');

    (result, digest)
}

fn decode_line<'a>(previous: &str, line: &'a [u8]) -> Result<(&'a [u8], String), PlanckError> {
    if line.len() <= 65 || line[64] != b' ' {
        return Err(PlanckError::CorruptJournal("invalid record format"));
    }

    let payload = &line[65..];
    let expected = checksum(previous, payload);

    if line[..64] != *expected.as_bytes() {
        return Err(PlanckError::CorruptJournal("record checksum mismatch"));
    }

    Ok((payload, expected))
}
