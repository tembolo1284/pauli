# Supervised execution

## Modes

Default builds support planning, read-only observations and simulation.

The `live-trading` feature compiles the authenticated order adapters.
The `submit_approved` example can place a real order; `cancel_order`
can request a real cancellation. The `live_key_check` and
`monitor_order` examples perform reads only. The `reconcile_order`
example collects read-only evidence and performs offline reconciliation.
The `complete_order` example is entirely offline, even in a build
with live-trading enabled.

## Credentials

The same selected dotenv file contains separate credentials:

- COINBASE_API_KEY_NAME
- COINBASE_API_SECRET
- COINBASE_TRADING_API_KEY_NAME
- COINBASE_TRADING_API_SECRET

The first pair must remain View-only.

The second pair must have View and Trade, without Transfer.

Both keys must target the approved portfolio.

## Supervised plan

The plan must have SupervisedLive mode, explicit operator confirmation
and an unexpired digest-bound payload.

Offline fixtures cannot reach the live entry point.

Version 2 plans bind the historical base increment, price increment
and minimum lot count from preview evidence into the plan digest.
Live final validation requires this metadata and compares the original
units against current product data. A legacy plan without historical
metadata remains inspectable but cannot be used for a new live send.

The initial pilot supports post-only USD buys for BTC, ETH and SOL,
with limit-price notional between $1 and $25.

## Final checks

Before transmission, the adapter checks:

- Trading permissions and portfolio identity.
- Agreement with the separately authenticated read-only portfolio.
- No existing open destination orders.
- No other unresolved local portfolio attempt.
- Current product restrictions, exact historical increments and the
  rounded-up minimum lot count, even if the payload still aligns.
- Fresh balances and market observations.
- A fresh clean venue preview.
- Commission estimate within the configured 1% reserve policy.
- Available USD covering that reserve.
- Approval expiry and exact payload identity.

The order is never automatically repriced.

A market move that makes the approved price non-passive, expiry, or
a commission estimate exceeding the reserve rejects execution.

## Ownership

All Pauli submitters must share the same durable portfolio-lock and
claim directories.

A portfolio lock is held through outcome persistence.

Other applications and manual account activity do not participate in
this lock. Use a controlled portfolio for the supervised pilot.

## Sending

A client-ID claim and send-start marker are synchronized before the
transport is invoked.

The trading HTTP client disables redirects and request retries.

A transport object attempts submission at most once.

The adapter sends the exact approved payload.

## Outcomes

The response and outcome-persistence result are retained separately.

A timeout or uncertain response requires reconciliation by client
order ID. It never permits automatic resubmission.

An accepted order may remain open. Acceptance is not execution.

The conservative pilot gate still blocks another portfolio attempt
if an earlier distinct attempt is not a clean recorded no-send without
a send marker. Recording completion does not yet change this gate.

Never delete a claim to bypass admission.

## Monitoring a saved acceptance

Use the original, canonical `*.attempt.json` file in the durable
claim directory. Its send-start and accepted outcome siblings must
exist and agree with the approval, claim timestamps and order identity.

The historical approval is validated at claim/send-start time, not
against its current expiry. OfflineOnly claims cannot access Coinbase.

The monitor authenticates with the View-only key and requests one
historical order using the saved venue ID:

```bash
cargo run -p pauli-submit --features live-trading --example monitor_order -- \
  .env_dev "$ATTEMPT_FILE"
```

Set ATTEMPT_FILE to the exact accepted live claim path. This command
does not place or cancel any order.

The authenticated portfolio and returned portfolio, order ID, client
ID, product, side, spot type, base-size units and limit configuration
must match.

Missing or inconsistent fields fail closed.

An unfamiliar status is unresolved.

A partial fill is cumulative base size, not a new fill.

FILLED requires the full approved quantity.

A reported terminal status does not establish fee or execution
reconciliation.

## Supervised cancellation

A separate, explicit operator confirmation is bound to the exact
accepted claim's venue order ID and original plan digest. It expires
after 60 seconds.

Cancellation does not need a new trade approval: it is intended only
to remove outstanding quantity, not create orders.

The following is an operator procedure for an **actual cancellation**,
not a development or test command. LOCK_DIR must be the same durable
lock directory used at submission.

```bash
cargo run -p pauli-submit --features live-trading --example cancel_order -- \
  --cancel-exact-saved-order .env_dev "$ATTEMPT_FILE" "$LOCK_DIR" operator
```

The example requires an interactive terminal, shows a read-only
observation and asks for the exact confirmation. It does not assume
that the order is still working when the operator confirms.

Under the portfolio lease, cancellation reloads the accepted claim,
checks both keys' permissions and portfolio scopes, and performs a
fresh targeted order lookup using the trading key.

Only OPEN orders with unfilled quantity and no pending cancellation
can proceed.

The elapsed time from lookup start to send must not exceed 15 seconds.

The executor creates and synchronizes a sibling
`*.attempt.cancel-intent.json` containing the exact target, request,
operator confirmation and pre-send observation.

Only then may it send one POST to Coinbase's batch-cancel endpoint,
with exactly one saved venue order ID.

No redirects or retries are permitted.

Once intent evidence exists, subsequent requests are blocked even
if a process died before sending.

An outcome file without its intent also blocks a new request.

A successful per-order response is an acknowledgment, not terminal
status.

Explicit per-order declines and uncertain outcomes also require
observation. The classified response is retained separately from
the outcome persistence result.

Repeat the read-only monitor to establish whether the venue reports
FILLED, CANCELLED, EXPIRED or FAILED.

An order may fill during cancellation; a cancelled order can have
a nonzero cumulative fill.

Reconcile individual executions and fees before accounting for
the terminal order.

Do not remove the original claim, send marker, cancellation intent
or outcome to enable a repeat request.

Do not copy accepted claims into a new execution directory.

Missing or malformed evidence requires manual review, not another
POST.

API references:

- [Get Order](https://docs.cdp.coinbase.com/api-reference/advanced-trade-api/rest-api/orders/get-order)
- [Cancel Orders](https://docs.cdp.coinbase.com/api-reference/advanced-trade-api/rest-api/orders/cancel-order)

## Durable observation and terminal execution reconciliation

The `reconcile_order` example has four subcommands:

- capture
- audit
- publish
- verify

The capture command uses only View-only authenticated GET requests.

The audit, publish and verify commands are offline.

None submits, edits or cancels an order.

Use the original accepted attempt path and a new evidence filename.

The collector verifies the key's portfolio and the saved order identity,
reads the order, follows bounded cursor pagination filtered by the
saved venue order ID and product, then reads the order again.

Raw order/fill responses are preserved in a versioned, checksummed,
create-new JSON file with a 1 MiB limit.

Missing final pages, repeated cursors, foreign fills, additional
proof-token requirements and conflicting duplicate fill entries
fail closed.

Example after an actual accepted order exists:

```bash
cargo run -p pauli-submit --features live-trading --example reconcile_order -- \
  capture .env_dev "$ATTEMPT_FILE" "$EVIDENCE_FILE"
```

### Historical instrument metadata

Version 2 claims retain their approved historical instrument metadata.

`SettlementUnits::from_claim` derives exact units from that record.

For the existing explicit-unit reconcile_order interface, supply
BASE_INCREMENT and PRICE_INCREMENT exactly as approved.

Equivalent decimal spellings are accepted.

The original bound minimum lot count is retained.

The instrument ID is CRYPTO:SPOT:BASE:USD.

Legacy claims without historical metadata require separately trusted
historical increments for the explicit-unit interface and use a
minimum journal lot count of one.

Never guess increments or treat current venue metadata as proof of
historical metadata.

Completion with complete_order requires bound historical instrument
evidence.

### Audit

```bash
cargo run -p pauli-submit --features live-trading --example reconcile_order -- \
  audit "$ATTEMPT_FILE" "$EVIDENCE_FILE" "$BASE_INCREMENT" "$PRICE_INCREMENT"
```

The audit requires exact identity and base-sized positive individual
executions.

Identical raw fill entries are deduplicated by entry ID.

Different entries reusing a trade ID are treated as ambiguous.

Existing pauli-reconcile code enforces increment multiples, order
limit price and overfill protection.

The audit independently compares:

- Sum of normalized lots to reported cumulative base filled size.
- Unique execution count to the reported number of fills.
- Sum of size times price to reported filled value.
- Sum of reported commissions to reported total fees.
- Order state and cumulative/value/fee/count/settled fields before
  and after the pagination scan.

Amount sums use checked unsigned decimal arithmetic with at most
18 fractional places.

No rounding tolerance, negative fee rebates, quote-sized executions
or unsupported precision is silently accepted.

Commission comparison checks the reported numerical amounts;
it does not establish fee currency, cash debit, wallet balance
or accounting P&L.

Venue rounding or missing/changed schema can require manual
investigation.

### Terminal checkpoint

A stable, settled FILLED, CANCELLED or EXPIRED order with all checks
consistent and no pending cancellation is eligible for an immutable
terminal checkpoint.

FAILED remains a manual-review status for an already-accepted order.

Nonterminal or changing evidence may be saved and audited but cannot
publish a terminal checkpoint.

```bash
cargo run -p pauli-submit --features live-trading --example reconcile_order -- \
  publish "$ATTEMPT_FILE" "$EVIDENCE_FILE" "$BASE_INCREMENT" "$PRICE_INCREMENT" "$NEW_DIRECTORY"

cargo run -p pauli-submit --features live-trading --example reconcile_order -- \
  verify "$ATTEMPT_FILE" "$NEW_DIRECTORY"
```

NEW_DIRECTORY must not exist.

The publisher retains:

- venue-evidence.json: original raw order and fill evidence.
- checkpoint/evidence.json: normalized recovery input and raw fills.
- checkpoint/journal.bin: reconstructed core lifecycle and executions.
- checkpoint/COMMITTED: existing pauli-recovery integrity seal.
- TERMINAL.json: final report, journal units and evidence/input hashes.

The baseline is reconstructed from the accepted claim, not an
original chronological venue event log.

For cancelled/expired orders it records a cancellation confirmation
before replaying executions using the core's late-fill behavior.

Full fills derive Filled from executions.

The original submit/cancel claim files are never modified.

Recovery recalculates the report, reconstructs the expected recovery
input, verifies the checkpoint seal, and compares the recovered core
status, lots and execution count.

An incomplete or corrupted directory must not be reused.

Checksums detect modification, not a malicious writer who can
replace both evidence and checksums.

The bracketed reads are not atomic. Matching values are evidence
of consistency, not proof of an immutable exchange-side history
snapshot.

This checkpoint is separate from any existing running core journal.

It does not post cash or positions to ferrumdesk.

It does not clear the conservative next-order gate or supply an
authenticated riskrt approval.

Targeted fills API:

- [List Fills](https://docs.cdp.coinbase.com/api-reference/advanced-trade-api/rest-api/orders/list-fills)

## Durable execution completion

A terminal checkpoint and a completion record are separate artifacts.

For a claim named HASH.attempt.json, the canonical sibling paths are:

- HASH.attempt.terminal/
- HASH.attempt.completion.json

The first is the immutable terminal checkpoint.

The second is the create-new execution completion record.

Keep the original claim and every sibling, including any send marker,
submission outcome, cancellation intent and cancellation outcome.

Do not relocate, replace or delete artifacts to get a passing result.

### Publish, record and verify

After capturing terminal evidence for a real accepted claim, publish
using the approved historical units, without providing manual units:

```bash
cargo run -p pauli-submit --example complete_order -- \
  publish "$ATTEMPT_FILE" "$EVIDENCE_FILE"

cargo run -p pauli-submit --example complete_order -- \
  record "$ATTEMPT_FILE" "$LOCK_DIR"

cargo run -p pauli-submit --example complete_order -- \
  verify "$ATTEMPT_FILE"
```

These three commands do not access credentials or the network.

The publish command requires that the canonical terminal directory
does not already exist.

An existing checkpoint may be verified. Never overwrite or silently
reinterpret it.

A noncanonical old checkpoint requires review. Publish a new canonical
checkpoint only from the original trustworthy evidence and approved
units.

Recording acquires the same portfolio lease as live submission and
cancellation.

It reloads the accepted claim, verifies the terminal checkpoint
and reconstructs its reconciliation report.

The completion record binds:

- Accepted claim identity.
- Historical instrument metadata.
- Terminal manifest hash.
- Optional cancellation intent hash.
- Optional cancellation outcome hash.
- Reconstructed settlement audit.
- Completion timestamp.

### Cancellation ordering

When a cancellation intent exists, terminal evidence must have
started strictly after that intent and any persisted cancellation
outcome.

A missing cancellation outcome does not itself establish cancellation;
later complete terminal evidence is required.

An orphan outcome or malformed/mismatched cancellation evidence
blocks completion.

The completion timestamp must not precede the end of terminal
observation.

### Recovery

Verification reconstructs the record and checks the saved version,
hashes, target and report.

Run verification over quiescent local files.

A future admission caller must hold the portfolio lease across
verification and its admission decision.

Checksums are not signatures.

A failed record or verification requires investigation, not retrying
the venue submission or cancellation.

Execution completion does not:

- Release a client-order-ID claim.
- Authorize another order.
- Post positions or cash to ferrumdesk.
- Integrate authenticated riskrt approval.
- Establish wallet or accounting reconciliation.

The live portfolio admission gate remains conservative.

## Offline end-to-end example

No dotenv file or live-trading feature is required.

Use a fresh directory, never the actual claim directory:

```bash
RUN_DIR=$(mktemp -d)

cargo run --offline --locked -p pauli-submit --example complete_order -- \
  demo "$RUN_DIR/completion"
```

The demo:

1. Creates an offline approval.
2. Invokes simulated submission once.
3. Persists the accepted outcome.
4. Collects fictional terminal evidence.
5. Recovers historical instrument units.
6. Reconstructs two fictional executions.
7. Publishes the terminal checkpoint.
8. Records and verifies durable completion.
9. Rejects a second client-order-ID claim.
10. Rejects a second completion record.
11. Preserves the original claim.

The terminal observation occurs after the approval expires.

The fictional order is partially filled and subsequently cancelled.

The example never invokes a cancellation adapter.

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

Use the exact attempt path printed in the demo output when running
the verify command.

The example's prices, quantities and timestamps are fictional.

## Scope of current validation

The fee check uses a fresh destination preview estimate.

It is not a guarantee that fees or balances cannot change before
execution.

The portfolio lock coordinates cooperating Pauli processes only.

Operator confirmation is a local audit record, not cryptographic
authentication or a riskrt service decision.

The monitor performs a single observation, not continuous background
polling.

Terminal completion is proof of supported execution reconciliation,
not proof of wallet balances or accounting settlement.

## Verification

The historical-unit and completion additions introduce no new
dependencies.

Retain the current workspace Cargo.lock.

After applying replacement files, build and test both default and
live-trading modes.

```bash
cargo fmt --all

cargo check --offline --workspace --all-targets --locked

cargo test --offline --workspace --locked

cargo clippy --offline --workspace --all-targets --locked -- -D warnings
```

Live-feature verification:

```bash
cargo check --offline -p pauli-submit \
    --all-targets \
    --features live-trading \
    --locked

cargo test --offline -p pauli-submit \
    --features live-trading \
    --locked

cargo clippy --offline -p pauli-submit \
    --all-targets \
    --features live-trading \
    --locked \
    -- -D warnings
```

If the pre-existing journal-lock tests fail under parallel execution,
inspect the failure and repeat with:

```bash
cargo test --offline --workspace --locked -- --test-threads=1
```

Do not assume a serial pass proves concurrency correctness.

These tests do not submit or cancel Coinbase orders.

The fixtures are fictional.

Before a separate authorized pilot, run live_key_check, which
performs no order creation.

Rotate any genuine credentials previously exposed.

A real supervised order requires a new passing preview, a fresh
operator-approved plan and the explicit submit_approved command.

Do not reuse offline fixtures or expired approval files.
