# Disk journal

## Scope

JournalWriter creates or reopens a standalone journal and appends
synchronized records.

Writers hold exclusive locks.

read_records acquires a shared lock and recovers structurally valid
records.

Coordinator adds lifecycle validation and state reconstruction.

## File structure

The file begins with these eight bytes:

    PAULIJ1\n

Each following frame contains:

| Field | Size | Encoding |
| --- | --- | --- |
| Payload length | 4 bytes | Unsigned big-endian |
| Payload CRC32 | 4 bytes | Unsigned big-endian |
| Payload | Declared length | Canonical P1 codec record |

Payload length must be between 1 and 1024 bytes.

CRC32 uses CRC-32/ISO-HDLC. It detects accidental corruption and is not
a cryptographic authentication mechanism.

## Creation

Creation uses create_new and never overwrites an existing path.

The writer acquires an exclusive lock before writing the header.

The header is synchronized before creation returns successfully.

On Unix, the parent directory is also synchronized.

New journal files request owner-only permissions on Unix.

## Append

Each append:

1. Checks the next sequence.
2. Encodes and frames the record.
3. Writes the frame.
4. Calls sync_all.
5. Advances the in-memory sequence after success.

Encoding and sequence errors do not poison the writer.

Write or synchronization errors poison the writer because the on-disk
result may be ambiguous.

Dropping the writer closes the file and releases its lock. It is not an
additional commit operation.

## Reopening

open_existing requires a complete, valid journal and an exclusive lock.

It returns validated records and resumes sequence numbering.

The file is synchronized before further append is allowed.

Coordinator::open_existing additionally reconstructs order state before
accepting commits.

## Reading

Readers use shared locks.

A reader fails immediately if a cooperative writer owns the journal.

Complete headers, bounded frame lengths, checksums, canonical payloads
and contiguous sequences are required.

A clean EOF between complete frames is valid.

## Failure boundaries

Incomplete frames fail recovery.

No automatic repair, truncation or record skipping occurs.

Loss of a complete final frame cannot be detected from the file alone.
An independently retained committed watermark or replication mechanism
would be required.

Successful sync_all requests persistence from the operating system.
Actual guarantees depend on the filesystem, device and deployment.

Directory-entry synchronization is implemented on Unix only.

## Checkpoints

Recovery checkpoint journals are immutable.

Do not use standalone-journal reopening to append to a checkpoint's
journal.bin.

See journal-restart.md for ownership and filesystem assumptions.
