# Journal restart and ownership

## Ownership

JournalWriter holds an exclusive file lock until it is dropped.

read_records holds a shared lock while scanning.

Lock acquisition is nonblocking. A competing owner causes an error
instead of waiting indefinitely.

The lock is held on the journal file itself.

## Reopening

JournalWriter::open_existing:

1. Opens an existing file without creating or truncating it.
2. Acquires the exclusive lock.
3. Validates the file header.
4. Validates every complete frame and checksum.
5. Validates contiguous record sequences.
6. Re-synchronizes the file.
7. Returns the writer and validated records.

Appending continues after the final validated sequence.

## Coordinator recovery

Coordinator::open_existing retains the lock while replaying records.

It rejects unknown orders, invalid lifecycle transitions, duplicate
registrations and insufficient retained-order capacity.

No new commit is accepted until replay succeeds.

A failed opening releases the file handle and its lock.

## Incomplete or corrupt journals

Reopening does not repair or truncate files.

An incomplete final frame, invalid checksum or record-limit failure
rejects the entire opening.

Preserve the file for investigation.

## Ambiguous synchronization outcomes

A complete record may exist after a previous synchronization error.

Reopening accepts structurally valid complete records and synchronizes
them again before further append.

Recovered local state still requires destination reconciliation.
An earlier failed call does not prove that its record or external
side effect was absent.

## Filesystem assumptions

Locks are advisory and require cooperating processes.

Do not replace, unlink, truncate or edit a journal while it is owned.

Locks protect the opened file, not every possible replacement at its
pathname.

Use a controlled local filesystem. Network and unusual filesystems
require separate validation.

## Immutable checkpoints

Do not reopen a recovery checkpoint's journal.bin for append.

Changing that file invalidates the checkpoint manifest and breaks
the checkpoint's immutability contract.

Restart examples use standalone journals.

## Remaining limitations

File locking does not provide authenticated account identity,
destination reconciliation or a live-trading readiness decision.

Automatic tail repair, rotation and compaction remain unimplemented.

Write and synchronization failure injection still requires further work.
