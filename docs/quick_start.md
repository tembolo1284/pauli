# Pauli Quick Start

## 1. Purpose

This guide builds the workspace and walks through Pauli's
offline examples, from a single in-memory order to a complete
reconciled order lifecycle.

Nothing in sections 2 through 9 loads credentials, contacts
Coinbase, or transmits an order.

## 2. Prerequisites

- Linux, macOS, or WSL2.
- Rust 1.85 or newer. The workspace uses edition 2024.
- Cargo, rustfmt, and Clippy.
- A local filesystem that supports advisory file locks.

Install the development components:

```bash
rustup update stable
rustup component add rustfmt clippy
```

No Coinbase account is required for the offline workflow.

## 3. Build and Validate

Run every command from the repository root.

```bash
cargo build --workspace --locked
```

Complete validation:

```bash
cargo fmt --all -- --check
cargo check --workspace --all-targets --locked
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
```

A default build contains no code that can create or cancel a
Coinbase order.

If `journal_reopen` reports one failure, see the known issue in
[Testing](testing.md). It is a test race, not a journal defect.

## 4. Create a Scratch Directory

Several examples write files and require a path that does not
exist yet.

```bash
RUN_DIR=$(mktemp -d)
```

Pauli never overwrites an existing journal, checkpoint, claim,
or evidence file. Rerunning an example needs a new path.

## 5. Order Lifecycle

```bash
cargo run -p pauli-core --example crypto_lifecycle
```

Expected output:

```text
order=demo-btc-0001 status=Created filled_lots=0 unfilled_lots=1000 executions=0
order=demo-btc-0001 status=SubmissionUnknown filled_lots=0 unfilled_lots=1000 executions=0
Repeated execution: Duplicate
order=demo-btc-0001 status=PartiallyFilled filled_lots=400 unfilled_lots=600 executions=1
order=demo-btc-0001 status=Cancelled filled_lots=500 unfilled_lots=500 executions=2
```

The example shows three behaviors that the rest of Pauli
depends on:

- A submission timeout becomes `SubmissionUnknown`. It is not
  retried.
- A repeated execution report is counted once.
- A fill that arrives after cancellation is still recorded.

## 6. Journal and Restart

```bash
cargo run -p pauli-core --example coordinator_restart -- \
    "$RUN_DIR/restart.journal"
```

Expected output:

```text
First restart: status=SubmissionUnknown sequence=3
Repeated execution after restart: Duplicate
Final: status=Filled filled_lots=100 executions=2 records=7
Offline restart complete; no orders submitted.
```

The coordinator journals each change and synchronizes it to
disk before the change becomes visible in memory.

Reopening the journal replays every record under an exclusive
lock before any new commit is accepted.

See [Persistence](persistence.md) for the file format.

## 7. Reconciliation Checkpoint

Publish a checkpoint from fictional venue fills, then recover it:

```bash
cargo run -p pauli-recovery --example durable_reconciliation -- \
    "$RUN_DIR/recovery"
```

Expected output:

```text
Published: records=5 source_fills=2 status=Filled
Recovered: filled_lots=100 executions=2 status=Filled
Checkpoint: /tmp/tmp.XXXXXXXXXX/recovery
Source evidence and journal verified.
Offline operation complete; no orders submitted.
```

Audit the checkpoint against a supplied venue order report:

```bash
cargo run -p pauli-recovery --example checkpoint_audit -- \
    "$RUN_DIR/recovery" \
    crates/pauli-recovery/fixtures/destination-order.json
```

Expected output:

```text
Checkpoint integrity: verified
Destination filled lots: 100
Recovered filled lots: 100
Quantity agreement: Equal
Status agreement: Consistent
Selected checks consistent: true
Read-only audit complete; no trading authorization implied.
```

Repeat the audit with `destination-order-short.json` to see a
disagreement. The example reports `LocalAhead { lots: 10 }`
and exits with an error.

## 8. Prepare an Order

```bash
cargo run -p pauli-intent --example preflight_dry_run
```

The example checks a fictional intent against fictional
product, permission, and balance snapshots, then prints the
exact Coinbase order payload it would send.

```text
Offline snapshot preflight passed
Limit-price notional: 9 USD
Required with configured buffer: 9.09 USD
Available: 10 USD
Trade permission available: false
```

Passing preflight does not reserve funds or authorize
submission.

## 9. Complete Offline Order Lifecycle

This is the most useful single command in the repository.

```bash
cargo run -p pauli-submit --example complete_order -- \
    demo "$RUN_DIR/completion"
```

Expected markers:

```text
Simulated submission calls: 1
Venue status: CANCELLED
Recovered filled lots: 1000000
Unique executions: 2
Terminal ready: true
Completion recovery matched: true
Second claim rejected: true
Second completion rejected: true
Original claim preserved: true
Offline operation; no new trading authorization implied.
```

The demo runs the same code path as a supervised live order,
with a simulated transport and fictional venue evidence:

1. Creates an offline approval.
2. Claims the client order ID and submits once.
3. Persists the accepted outcome.
4. Collects terminal evidence for a partially filled,
   cancelled order.
5. Reconstructs two executions using the approved units.
6. Publishes the terminal checkpoint.
7. Records and verifies durable completion.
8. Rejects a second claim and a second completion record.

Inspect what was written:

```bash
find "$RUN_DIR/completion" -type f | sort
```

The demo prints the exact attempt path. Verify it again at any
time:

```bash
cargo run -p pauli-submit --example complete_order -- \
    verify "$ATTEMPT_FILE"
```

Set `ATTEMPT_FILE` to the printed `*.attempt.json` path.

## 10. Example Index

Examples are grouped by what they are able to reach.

### 10.1 Offline

No credentials, no network.

| Crate | Example | Arguments |
|-------|---------|-----------|
| `pauli-core` | `crypto_lifecycle` | none |
| `pauli-core` | `codec_roundtrip` | none |
| `pauli-core` | `replay_crypto` | none |
| `pauli-core` | `disk_recovery` | `NEW_FILE` |
| `pauli-core` | `journal_restart` | `NEW_FILE` |
| `pauli-core` | `coordinated_recovery` | `NEW_FILE` |
| `pauli-core` | `coordinator_restart` | `NEW_FILE` |
| `pauli-coinbase` | `submission_outcomes` | none |
| `pauli-coinbase` | `client_order_search` | none |
| `pauli-coinbase` | `order_observation` | none |
| `pauli-reconcile` | `execution_preview` | none |
| `pauli-reconcile` | `cumulative_check` | none |
| `pauli-recovery` | `durable_reconciliation` | `NEW_DIR` |
| `pauli-recovery` | `checkpoint_audit` | `CHECKPOINT_DIR ORDER_JSON` |
| `pauli-intent` | `dry_run` | none |
| `pauli-intent` | `preflight_dry_run` | none |
| `pauli-submit` | `operator_plan` | `--demo NEW_DIR` |
| `pauli-submit` | `supervised_transport` | `NEW_DIR` |
| `pauli-submit` | `complete_order` | `demo NEW_DIR` |

### 10.2 Read-Only Coinbase

These contact Coinbase but cannot create or cancel an order.

| Crate | Example | Arguments | Key |
|-------|---------|-----------|-----|
| `pauli-coinbase` | `public_product` | `PRODUCT` | none |
| `pauli-coinbase` | `readonly_accounts` | `[ENV_FILE]` | View |
| `pauli-coinbase` | `readonly_history` | `[ENV_FILE] [PRODUCT]` | View |
| `pauli-coinbase` | `client_order_search` | `--live ENV_FILE CLIENT_ORDER_ID PRODUCT SIDE` | View |
| `pauli-coinbase` | `order_observation` | `--live ENV_FILE VENUE_ORDER_ID CLIENT_ORDER_ID PRODUCT SIDE` | View |
| `pauli-intent` | `live_preflight` | `ENV_FILE PRODUCT LOTS LIMIT_TICKS [--venue-preview]` | View |
| `pauli-intent` | `market_preview` | `ENV_FILE PRODUCT LOTS NEW_EVIDENCE_PATH` | View |

`ENV_FILE` defaults to `.env_dev` where it is optional.

The simplest connectivity check needs no key at all:

```bash
cargo run -p pauli-coinbase --example public_product -- BTC-USD
```

### 10.3 Live-Trading Feature

These require `--features live-trading` and are covered in
[Operations](operations.md).

| Example | Effect |
|---------|--------|
| `live_key_check` | Reads permissions for both keys |
| `monitor_order` | Reads one saved accepted order |
| `reconcile_order` | Reads evidence, then audits offline |
| `submit_approved` | **Can place a real order** |
| `cancel_order` | **Can cancel a real order** |

Do not run the last two as an experiment.

## 11. Working with Individual Packages

```bash
cargo test -p pauli-core
cargo test -p pauli-submit --test execution_flow
cargo clippy -p pauli-submit --all-targets -- -D warnings
```

Generate API documentation:

```bash
cargo doc --workspace --no-deps --open
```

## 12. Troubleshooting

### File or Directory Already Exists

Journals, checkpoints, claims, and evidence files are created
with create-new semantics.

Choose a new path. Do not delete an artifact that belongs to a
real order.

### Journal Lock Unavailable

Another process owns the journal, or a reader tried to scan a
journal that a writer holds.

Locks are nonblocking. Close the owner and retry.

### Target Requires the Features: live-trading

The example is gated. Add `--features live-trading` only after
reading [Operations](operations.md).

### Cannot Open Credential File

The example could not read the dotenv file. The default path
is `.env_dev` in the current directory.

### Plan Is Not Currently Valid

Plans and approvals expire within 30 seconds by design.

Collect new preview evidence and approve a new plan. Do not
edit timestamps in a saved file. The digest will not match.

## 13. Recommended Daily Workflow

```bash
cargo fmt --all
cargo check --workspace --all-targets --locked
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
```

Before changing anything in `pauli-submit`:

```bash
cargo test -p pauli-submit --features live-trading --locked
```

## 14. Related Documentation

- [Architecture](architecture.md)
- [Persistence](persistence.md)
- [Operations](operations.md)
- [Testing](testing.md)
- [Roadmap](roadmap.md)
