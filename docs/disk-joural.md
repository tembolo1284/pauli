# Disk journal

## Current scope

JournalWriter creates a new journal and appends synchronized records.

read_records recovers structurally valid records from a quiescent file.

The recovered records must then pass replay for lifecycle validation.

There is no existing-file append mode, rotation, repair or automatic
truncation.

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

## Writer behavior

Creation uses create_new, so an existing path is never overwritten.

The file header is synchronized before creation returns successfully.
On Unix, the parent directory is also synchronized.

Each append:

1. Checks the next sequence number.
2. Encodes the record.
3. Builds its frame.
4. Writes the complete frame.
5. Calls sync_all.
6. Advances the in-memory sequence only after success.

An encoding or sequence error does not poison the writer.

A write or synchronization error poisons the writer. No subsequent
append is accepted because the on-disk result may be ambiguous.

Dropping the writer performs no additional commit operation.

## Ownership

The writer owns its file handle and cannot reopen an existing file.

This prevents competing Pauli writers from independently creating the
same path. It is not a general file locking mechanism.

Other processes must not modify, replace or truncate an active journal.

Recovery must run after the writer has closed or while an external
coordination mechanism guarantees the file is quiescent.

Existing-file append support requires exclusive writer locking before
it can be introduced.

## Recovery

Recovery requires:

- A valid file header.
- Bounded frame lengths.
- Complete frame headers and payloads.
- Matching payload checksums.
- Valid canonical records.
- Contiguous sequences starting at 1.
- A caller-supplied record count limit.

Incomplete final frames fail recovery. The reader does not discard,
repair or truncate data.

A clean EOF between complete frames is valid.

Loss of a complete final frame cannot be detected from this file alone.
Detecting that requires an independently retained committed watermark
or another replication mechanism.

## Durability boundaries

Successful sync_all requests persistence from the operating system.
Actual guarantees depend on the filesystem, device and deployment.

Parent directory synchronization is implemented on Unix only.
Equivalent creation durability is not established here on other
platforms.

The journal does not yet persist instrument metadata, account identity
or risk approvals.

The writer validates structural records and sequences, not lifecycle
transitions. The future service coordinator must validate commands
before journaling them and applying state changes.

## Next implementation stage

Add a coordinator that owns both the journal and order manager.

It must validate a proposed transition, persist it, and only then
publish the corresponding committed state or external command.

Further work must cover existing-file locking, restart append,
ambiguous I/O outcomes and injected write/synchronization failures.

No exchange submission is implemented in this version.
