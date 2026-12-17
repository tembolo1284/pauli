# Pauli Persistence

## 1. Purpose

This document specifies every file Pauli writes: the record
codec, the journal, recovery checkpoints, and the per-order
artifacts in the claim directory.

It also states what each file does and does not prove.

## 2. Artifact Map

| Artifact | Written by | Format | Appendable |
|----------|-----------|--------|------------|
| Standalone journal | `pauli-core` | Framed binary, P1 payloads | Yes, by one writer |
| Recovery checkpoint | `pauli-recovery` | Directory of three files | No |
| Preview evidence | `pauli-intent` | JSON envelope with SHA-256 | No |
| Approved plan | `pauli-submit` | JSON with digest | No |
| Attempt files | `pauli-submit` | JSON, one file per fact | No |
| Venue evidence | `pauli-submit` | JSON envelope with SHA-256 | No |
| Terminal checkpoint | `pauli-submit` | Directory | No |
| Completion record | `pauli-submit` | JSON | No |
| Portfolio lock | `pauli-submit` | Empty lock file | Not applicable |

## 3. Common Rules

Every file except the standalone journal is written once.

- Files are created with create-new semantics. An existing
  path is never overwritten.
- On Unix, new files request owner-only permissions (0600).
- A file is synchronized before its creation is reported as
  successful.
- On Unix, the parent directory is synchronized as well.
  Directory-entry durability is not established on other
  platforms.
- Reads are bounded. Oversized files are rejected.

| Limit | Value |
|-------|-------|
| Journal record payload | 1024 bytes |
| `pauli-submit` JSON file | 1 MiB |
| Preview evidence file | 1 MiB |
| Checkpoint evidence or journal file | 32 MiB |
| Checkpoint baseline records | 10,000 |
| Checkpoint source fills | 10,000 |

A successful `sync_all` requests persistence from the
operating system. The actual guarantee depends on the
filesystem, the device, and the deployment.

## 4. Record Codec (P1)

A record is one ASCII line with fields separated by a vertical
bar. The codec returns the line without a newline.

Identifiers are limited to ASCII letters, digits, and the
characters `-`, `_`, `.`, and `:`. No escaping is needed.

Unsigned integers use canonical decimal spelling: no sign, no
leading zeros, no whitespace, and they must fit in `u64`.
Sequence numbers are positive.

### 4.1 Registration Record

| # | Field | Values |
|---|-------|--------|
| 1 | Format version | `P1` |
| 2 | Sequence | Positive integer |
| 3 | Action | `register` |
| 4 | Client order ID | At most 64 bytes |
| 5 | Instrument ID | At most 128 bytes |
| 6 | Side | `buy`, `sell` |
| 7 | Quantity | Lots |
| 8 | Kind | `market`, `limit` |
| 9 | Price | Ticks, or `-` for a market order |
| 10 | Time in force | `day`, `gtc`, `ioc`, `fok` |

```text
P1|1|register|order-1|CRYPTO:SPOT:BTC:USD|buy|1000|limit|9000000|gtc
```

### 4.2 Event Record

| # | Field | Values |
|---|-------|--------|
| 1 | Format version | `P1` |
| 2 | Sequence | Positive integer |
| 3 | Action | `event` |
| 4 | Client order ID | The order the event applies to |
| 5 | Event kind | See below |

Event kinds:

    submission_started
    submission_uncertain
    acknowledged
    cancel_requested
    cancel_rejected
    cancel_confirmed
    rejected
    execution

An execution appends three fields: execution ID, incremental
quantity in lots, and price in ticks.

```text
P1|4|event|order-1|execution|exec-1|400|8999999
```

### 4.3 What the Codec Validates

The codec validates structure and canonical spelling only.

A syntactically valid mutation passes. Changing a quantity
from 100 to 101 is still valid text. Corruption detection is
the journal frame's job, and sequencing and lifecycle validity
are replay's job.

Instrument metadata, risk approval, account identity, and
destination identity are not encoded in P1.

## 5. Journal File

The file begins with eight bytes:

    PAULIJ1\n

Each following frame contains:

| Field | Size | Encoding |
|-------|------|----------|
| Payload length | 4 bytes | Unsigned big-endian |
| Payload CRC-32 | 4 bytes | Unsigned big-endian |
| Payload | Declared length | One P1 record |

Payload length must be between 1 and 1024 bytes.

The checksum is CRC-32/ISO-HDLC. It detects accidental
corruption and is not authentication.

### 5.1 Creation

`JournalWriter::create` never overwrites an existing path. It
takes the exclusive lock before writing the header, and the
header is synchronized before creation returns.

### 5.2 Append

Each append:

1. Checks that the record carries the next sequence.
2. Encodes and frames the record.
3. Writes the frame.
4. Calls `sync_all`.
5. Advances the in-memory sequence.

An encoding or sequence error does not affect the writer.

A write or synchronization error poisons the writer. The
on-disk result is ambiguous, so no further append is accepted.

Dropping the writer closes the file and releases its lock.
It is not an additional commit.

### 5.3 Reading

A reader requires a complete header, bounded frame lengths,
matching checksums, canonical payloads, and contiguous
sequences starting at 1.

A clean end of file between complete frames is valid.

Readers accept a record limit. Exceeding it is an error, not a
truncated result.

## 6. Journal Ownership and Restart

| Operation | Lock | Behavior on contention |
|-----------|------|------------------------|
| `JournalWriter::create` | Exclusive | Error |
| `JournalWriter::open_existing` | Exclusive | Error |
| `read_records` | Shared | Error |

Lock acquisition is nonblocking. A competing owner causes an
immediate error instead of a wait.

`JournalWriter::open_existing`:

1. Opens the file without creating or truncating it.
2. Takes the exclusive lock.
3. Validates the header, every frame, and every sequence.
4. Synchronizes the file again.
5. Returns the writer and the validated records.

The second synchronization matters. A complete record may
exist after an earlier synchronization error, and it is made
durable before any new append.

`Coordinator::open_existing` keeps the lock while it replays
the records into fresh state. It rejects unknown orders,
invalid transitions, duplicate registrations, and insufficient
capacity. No commit is accepted until replay succeeds.

### 6.1 Filesystem Assumptions

Locks are advisory and require cooperating processes.

A lock protects the opened file, not every possible
replacement at its pathname. Do not replace, unlink, truncate,
or edit a journal while it is owned.

Use a controlled local filesystem. Network filesystems need
separate validation.

## 7. Journal Failure Boundaries

| Condition | Result |
|-----------|--------|
| Incomplete final frame | Opening fails |
| Checksum mismatch | Opening fails |
| Sequence gap or repeat | Opening fails |
| Record limit exceeded | Opening fails |
| Unknown format version | Opening fails |

A failed opening leaves the file byte-for-byte unchanged.

There is no automatic repair, truncation, record skipping,
rotation, or compaction. Preserve a failing file for
investigation.

Loss of a complete final frame cannot be detected from the
file alone. That would need an independently retained
watermark or replication.

## 8. Recovery Checkpoint

A checkpoint directory is immutable after publication.

| File | Contents |
|------|----------|
| `evidence.json` | Baseline P1 records, instrument units, and raw source fills |
| `journal.bin` | Baseline records followed by normalized executions |
| `COMMITTED` | Format version and SHA-256 of the other two files |

### 8.1 Publication

Before any file is created, publication validates the
evidence, replays the baseline, normalizes the source fills,
previews their effect, and replays the resulting sequence.

Invalid evidence does not create a directory.

Files are then written in a fixed order:

1. `evidence.json`.
2. `journal.bin`, through a coordinator, one synchronized
   record at a time.
3. `COMMITTED`, last.

The directory must be new and its parent must exist.

An I/O failure can leave an incomplete directory. Do not reuse
it. Treat any publication error as uncertain and inspect the
result through recovery.

### 8.2 Recovery

Recovery requires all three files. It:

1. Verifies both hashes against `COMMITTED`.
2. Reconstructs the expected record list from `evidence.json`.
3. Reads `journal.bin` and requires an exact match.

Recovery performs no writes. Run it on a quiescent directory.

Never reopen a checkpoint's `journal.bin` for append. Doing so
invalidates the manifest.

### 8.3 Cumulative Check

Checkpoint integrity and agreement with the venue are separate
questions. `check_cumulative` compares recovered lots with a
venue order report.

| Result | Meaning |
|--------|---------|
| `Equal` | Recovered and reported quantities agree |
| `MissingExecutions` | Venue reports more than was recovered |
| `LocalAhead` | Recovered quantity exceeds the venue report |

| Venue status | Consistent when |
|--------------|-----------------|
| `FILLED` | Reported quantity equals the full order |
| `OPEN`, `CANCELLED`, `EXPIRED` | Reported quantity is below the full order |
| `FAILED` | Reported quantity is zero |
| Anything else | Unresolved |

Neither mismatch establishes which side is wrong. The report
and the fills may have been captured at different times.

## 9. Claim Directory

Each submission attempt owns a family of sibling files. The
stem is a SHA-256 hash of destination, portfolio ID, and
client order ID.

| File | Written when | Contents |
|------|--------------|----------|
| `HASH.attempt.json` | Claim | Scope, claim time, the full approved plan |
| `HASH.attempt.started.json` | Just before sending | Plan digest, client order ID, start time |
| `HASH.attempt.outcome.json` | After the attempt | Accepted, declined, uncertain, or not sent |
| `HASH.attempt.cancel-intent.json` | Before a cancel request | Target, operator confirmation, pre-send observation |
| `HASH.attempt.cancel-outcome.json` | After a cancel request | Intent hash and classified reply |
| `HASH.attempt.terminal/` | Terminal reconciliation | See section 10 |
| `HASH.attempt.completion.json` | Completion | Hashes binding all of the above |

### 9.1 Reading the State of an Attempt

`inspect_attempt` reads these files and reports one state.

| Files present | `AttemptState` | Meaning |
|---------------|----------------|---------|
| Attempt only | `ClaimOnly` | Claimed, outcome unknown |
| Attempt and marker | `SendStartedOutcomeMissing` | A send may have happened |
| Outcome `accepted` | `AcceptedRecorded` | Monitor the venue order |
| Outcome `declined` | `DeclineRecorded` | Review the decline |
| Outcome `uncertain` | `UncertainRecorded` | Reconcile by client order ID |
| Outcome `not_sent_this_run` | `NotSentThisRunRecorded` | This run did not send |

Only `NotSentThisRunRecorded` with no send-start marker counts
as a clean no-send.

Missing outcome evidence never authorizes another send.

An accepted outcome without a send-start marker is not
monitorable.

### 9.2 Rules

- Never delete a claim to allow another attempt.
- Never copy claims into a different directory.
- Never edit a file to make verification pass.
- Keep every sibling for the life of the record.

### 9.3 Lock Directory

The portfolio lock is a file named by a hash of destination
and portfolio ID, held with an exclusive advisory lock.

The directory must already exist. Every cooperating process
must point at the same one. Do not delete or replace lock
files while processes are running.

## 10. Terminal Checkpoint Directory

| Path | Contents |
|------|----------|
| `venue-evidence.json` | Raw order reads and fill pages, checksummed |
| `checkpoint/evidence.json` | Normalized recovery input and raw fills |
| `checkpoint/journal.bin` | Reconstructed lifecycle and executions |
| `checkpoint/COMMITTED` | Recovery checkpoint seal |
| `TERMINAL.json` | Audit report, journal units, evidence and input hashes |

The journal is reconstructed from the accepted claim. It is
not a chronological recording of original venue events.

For a cancelled or expired order, the baseline records a
cancellation confirmation and then replays the executions,
relying on the lifecycle's late-fill behavior. A full fill
reaches `Filled` through its executions.

The canonical location is `HASH.attempt.terminal/`. The
completion record requires it there.

## 11. What a Valid File Does Not Prove

A verified checkpoint or completion record does not establish:

- That the execution history is complete, beyond the checks
  made at capture time.
- Current order status at the venue.
- Wallet balances, fee currency, or accounting P&L.
- Authenticated authorship. Checksums are not signatures.
- Permission to trade again.

## 12. Related Documentation

- [Architecture](architecture.md)
- [Operations](operations.md)
- [Testing](testing.md)
- [Roadmap](roadmap.md)
