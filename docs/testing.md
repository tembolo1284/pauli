# Pauli Testing

## 1. Purpose

This document describes how Pauli is tested, how to run the
suites, what each suite is responsible for, and what is not
yet covered.

Correctness and fail-closed behavior take priority over
everything else.

## 2. Ground Rules

- No test contacts Coinbase. The suite runs with no network.
- No test loads credentials.
- Every fixture is fictional. Prices, quantities, identifiers,
  and timestamps are invented.
- Tests that cover the live path assert that it is rejected
  before credentials are read or a connection is attempted.
- A passing suite does not authorize live trading.

## 3. Test Organization

Each crate keeps its integration tests in a `tests/`
directory, one file per subject.

A small number of unit tests sit beside the code they cover,
where they need private items.

    crates/pauli-core/tests/
    crates/pauli-coinbase/tests/
    crates/pauli-intent/tests/
    crates/pauli-reconcile/tests/
    crates/pauli-recovery/tests/
    crates/pauli-submit/tests/

Shared helpers for the submit suites live in
`crates/pauli-submit/tests/support/mod.rs`.

There are no documentation tests.

## 4. Validation Commands

Complete workspace validation:

```bash
cargo fmt --all -- --check
cargo check --workspace --all-targets --locked
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
```

Validation with the live adapters compiled in:

```bash
cargo check -p pauli-submit --all-targets \
    --features live-trading --locked

cargo test -p pauli-submit \
    --features live-trading --locked

cargo clippy -p pauli-submit --all-targets \
    --features live-trading --locked -- -D warnings
```

These commands do not submit or cancel anything. The feature
adds a small number of gate tests. It adds no test that uses
the network.

Run one package, one suite, or one test:

```bash
cargo test -p pauli-core
cargo test -p pauli-core --test lifecycle
cargo test -p pauli-core --test lifecycle complete_fill_wins_cancel_race
```

Keep going after a failure, and show test output:

```bash
cargo test --workspace --locked --no-fail-fast
cargo test -p pauli-submit --test execution_flow -- --nocapture
```

Run serially:

```bash
cargo test --workspace --locked -- --test-threads=1
```

## 5. Suite Inventory

### 5.1 pauli-core

| Suite | Validates |
|-------|-----------|
| `validation` | Identifier character set and length, nonzero quantities and prices |
| `instrument` | Exact decimal formatting, scale limits, minimum quantity |
| `lifecycle` | Every transition, deduplication, overfill, cancel races, late fills |
| `manager` | Registration, capacity, retention, misrouted events |
| `replay` | Contiguous sequencing, invalid histories, reconstruction |
| `codec` | Round trips, canonical spelling, malformed and truncated records |
| `coordinator` | Journal-then-publish ordering, nothing journaled on rejection |
| `coordinator_restart` | State across restart, lock release on failed open |
| `journal_reopen` | Reopen, locking, corruption, incomplete tail, record limit |

### 5.2 pauli-coinbase

| Suite | Validates |
|-------|-----------|
| `products` | Product to instrument conversion, exact increments |
| `book` | Top-of-book decoding, timestamps, missing sides |
| `snapshots` | Portfolio scope, duplicate accounts, read-only key policy |
| `history` | Pagination results, duplicate and conflicting observations |
| `preview` | Preview request shape and response classification |
| `submission` | Accepted, declined, and uncertain classification |
| `reconciliation` | Order observation and client-order-ID search |

### 5.3 pauli-intent

| Suite | Validates |
|-------|-----------|
| `decimal` | Exact arithmetic, canonical form, overflow |
| `contracts` | Fingerprint stability, approval time bounds |
| `preparation` | Exact payload, quantity and notional caps |
| `preflight` | Freshness, increments, restrictions, balances, permissions |
| `preflight_reports` | Structured insufficient-balance rejection |
| `market` | Passive price selection, stale and crossed books |
| `evidence` | Evidence round trip, intent binding, tamper detection |

### 5.4 pauli-reconcile and pauli-recovery

| Suite | Validates |
|-------|-----------|
| `executions` | Lot and tick normalization, deduplication, overfill |
| `cumulative` | Quantity and status agreement with a venue report |
| `checkpoint` | Publish, recover, tamper detection, no overwrite |
| `cumulative_checkpoint` | Integrity does not override a conflicting report |

### 5.5 pauli-submit

| Suite | Validates |
|-------|-----------|
| `plans_and_guards` | Confirmation text, expiry, digest, one-send claims |
| `account_lock` | One owner per portfolio |
| `execution_flow` | Single attempt, no retry, outcome survives storage failure |
| `monitor_cancel` | Identity checks, once-only cancellation, racing fills |
| `terminal_reconcile` | Audit comparisons, checkpoint round trip, tampering |
| `live_gate` | Offline and expired plans rejected before any I/O |

`live_gate` contains tests only when `live-trading` is
enabled. It reports zero tests in a default run.

## 6. Behaviors That Must Stay Tested

These are the properties a change is most likely to break
without anyone noticing. Each has at least one named test.

| Property | Suite |
|----------|-------|
| A timeout is not retried | `execution_flow` |
| An accepted response is not lost when storage fails | `execution_flow` |
| A send-marker failure prevents the transport call | `execution_flow` |
| A claim blocks a second attempt after the permit is dropped | `plans_and_guards` |
| A new plan digest does not bypass a client-ID claim | `plans_and_guards` |
| Cancellation is once only, and an acknowledgment is not terminal | `monitor_cancel` |
| A repeated execution is counted once across restart | `coordinator_restart` |
| An invalid transition is not journaled | `coordinator` |
| A failed reopen leaves the file unchanged | `journal_reopen` |
| A changed order during pagination blocks publication | `terminal_reconcile` |
| An existing checkpoint is not overwritten | `checkpoint` |

Do not delete or weaken one of these to make a change pass.

## 7. Fixtures

| Fixture | Used by |
|---------|---------|
| `pauli-coinbase/fixtures/submissions.json` | Submission classification |
| `pauli-coinbase/tests/fixtures/history.json` | History reports |
| `pauli-coinbase/tests/fixtures/previews.json` | Preview responses |
| `pauli-intent/fixtures/preflight.json` | Preflight snapshots |
| `pauli-recovery/fixtures/recovery.json` | Checkpoint input |
| `pauli-recovery/fixtures/destination-order*.json` | Cumulative audit |
| `pauli-submit/fixtures/preview-record.json` | Plans and approvals |
| `pauli-submit/fixtures/monitor-cancel.json` | Monitoring and cancellation |
| `pauli-submit/fixtures/terminal-evidence.json` | Terminal reconciliation |

Several fixtures are shared with the examples. Changing one
changes example output as well.

Fixtures carry fixed timestamps. Most tests pass explicit
clock values instead of reading the system clock, so results
do not depend on when they run.

## 8. Filesystem Tests

Journal, checkpoint, lock, and claim tests write to unique
directories under the system temporary directory and remove
them when the test ends.

These tests use real files and real advisory locks. They need
a local filesystem that supports `flock`-style locking.

`lock_is_visible_to_another_process` starts a second copy of
the test binary to prove that a journal lock is enforced
across processes. The child is selected with the
`PAULI_TEST_LOCK_PATH` environment variable. That variable has
no meaning outside the test suite.

## 9. Known Issue: journal_reopen Under Parallel Execution

`record_limit_failure_does_not_change_file` in
`crates/pauli-core/tests/journal_reopen.rs` fails
intermittently when the suite runs with the default parallel
test threads.

Symptom:

```text
assertion failed: JournalWriter::open_existing(&path, 2).is_ok()
```

It passes every time when run serially, and every time when
`lock_is_visible_to_another_process` is skipped.

The likely cause is in the test harness, not the journal. The
subprocess test spawns a child while other test threads hold
journal files open. Until the child finishes starting, it
holds a copy of those descriptors. An advisory lock belongs to
the open file, so it can briefly outlive the `close` in the
parent, and the next exclusive open in the same test is
refused.

Workaround:

```bash
cargo test -p pauli-core --test journal_reopen -- --test-threads=1
```

A serial pass does not prove anything about concurrency. The
proper fix is to isolate the subprocess test from the others,
for example by moving it into its own test file.

## 10. Coverage Gaps

Stated plainly, so nobody assumes otherwise:

- No complete real-order lifecycle has been run against
  Coinbase.
- No injected write or synchronization failures for the
  journal. The poisoned-writer path is not exercised by a
  failing disk.
- No property-based or fuzz testing of the codec, the decimal
  parser, or the journal reader.
- No crash-consistency testing, such as killing a process
  between the send-start marker and the outcome record.
- No continuous integration workflow in the repository.
- No pinned toolchain file. `rust-version` is 1.85, and
  results on newer compilers depend on local lint versions.
- No validation on Windows or on network filesystems.

## 11. Adding Tests

Put an integration test in the `tests/` directory of the crate
that owns the behavior. Prefer an existing suite over a new
file.

For anything on the submission path:

- Use the simulated transport and a fake clock.
- Assert the number of transport calls, not only the result.
- Assert what was written to disk, including what was not.
- Assert that an error leaves earlier evidence unchanged.

Use fixed timestamps. Avoid sleeps.

A test that needs a subprocess or exclusive access to a shared
resource belongs in its own test file.

## 12. Regression Policy

Every confirmed correctness defect gets a regression test
where practical. The test should:

1. Reproduce the original defect.
2. Fail before the correction.
3. Pass after the correction.
4. Remain part of routine validation.

Do not remove a failing test to restore a green build.

## 13. Definition of Done

- [ ] Formatting passes.
- [ ] Strict Clippy passes in default and `live-trading` builds.
- [ ] Workspace tests pass.
- [ ] `pauli-submit` tests pass with `live-trading`.
- [ ] Failure cases are tested, not only the success path.
- [ ] No new path can send without a claim and a marker.
- [ ] No existing evidence file can be overwritten.
- [ ] Offline examples still run and print their markers.
- [ ] Documentation is updated.

## 14. Related Documentation

- [Quick Start](quick_start.md)
- [Architecture](architecture.md)
- [Persistence](persistence.md)
- [Operations](operations.md)
- [Roadmap](roadmap.md)
