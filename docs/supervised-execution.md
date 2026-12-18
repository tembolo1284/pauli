# Supervised execution

## Scope and modes

Default builds support planning, simulation and read-only workflows.
The `live-trading` feature compiles live adapters. Only
`submit_approved` and `cancel_order` can mutate Coinbase orders.
`live_key_check`, `monitor_order` and `reconcile_order capture`
perform read-only operations. The remaining reconciliation commands,
`complete_order` and `portfolio_status` are entirely offline.

The initial pilot supports post-only USD spot buys of BTC, ETH or SOL
with limit notional between $1 and $25. A successful test, preview,
completion or local admission report is not trade authorization.

## Credentials and ownership

Keep the View-only and View+Trade (no Transfer) Ed25519 key pairs
in the selected dotenv file:

- COINBASE_API_KEY_NAME
- COINBASE_API_SECRET
- COINBASE_TRADING_API_KEY_NAME
- COINBASE_TRADING_API_SECRET

Both keys must target the approved portfolio. Never expose secrets.
Rotate genuine credentials previously exposed.

All cooperating Pauli processes must use the same durable claim and
portfolio-lock directories. Never delete or replace lock files while
processes are running. Keep offline demonstrations separate from live
claim directories. External applications and manual account activity
do not participate in these locks.

## Approval and final validation

A SupervisedLive approval binds the exact payload, portfolio, client
ID, preview evidence and expiry. Version 2 plans bind historical base
increment, price increment and minimum lot count. Legacy plans lacking
those units remain historically inspectable but cannot be sent live.

Before transmission the adapter requires:

- Matching View-only and trading key scopes and required permissions.
- Completion-aware local portfolio admission.
- No existing open destination orders.
- Current product availability, exact historical increments and
  rounded-up minimum lot count, even if the payload still aligns.
- Fresh balances, book and clean venue preview.
- Commission estimate within the configured 1% reserve and sufficient USD.
- A valid, unexpired approval of the unchanged payload.

A non-passive approved price, stale observations, insufficient funds,
excess commission or changed units block execution. The order is never
automatically repriced. The reserve is not a guarantee of actual fees.

## Durable submission and restart

The portfolio lease is held through all checks, claim creation, one
transport invocation and outcome persistence. A client-ID claim and
send-start marker are synchronized before the adapter may send.
The client disables redirects and retries.

A classified observed response is retained separately from any
outcome-persistence failure. Accepted is not filled. A timeout or
uncertain result requires client-ID reconciliation, never automatic
resubmission. An absent outcome does not prove the order was not sent.

A claim is not deleted after success, failure, cancellation or
completion. A new order must have a distinct client order ID and a
fresh approval.

## Completion-aware local admission

Under the portfolio lease, Pauli scans durable attempt artifacts
and validates each claim's historical approval, scope and filename
before applying portfolio filtering.

The scan is bounded to 100,000 directory entries and 10,000 attempt
scopes. Invalid filenames, nonregular records, orphan siblings or
unknown attempt artifact types fail closed.

Different valid portfolio claims are isolated; corruption that
prevents proving a claim's identity blocks the scan.

For the selected portfolio and execution mode:

| Prior distinct claim | Local admission |
|---|---|
| No-send recorded, no send marker or additional evidence | Clear |
| Accepted with fully reverified durable completion | Clear |
| Claim only or send marker with missing outcome | Blocked |
| Uncertain, declined or no-send after marker | Blocked |
| Accepted without verified completion | Blocked |
| Wrong execution mode | Blocked |

A terminal checkpoint alone is insufficient. Completion is reconstructed
from the original claim, checkpoint and cancellation evidence on
every admission scan; there is no cached success flag.

The same client ID is always blocked, regardless of completion.

The live validator explicitly distinguishes its own phases:

1. Before a new claim.
2. After this invocation creates that exact claim.
3. After this invocation persists its send marker.

Only that invocation may pass its current marker.

On restart every request starts at the new claim gate and may not
resume an already claimed ID.

The offline diagnostic takes a cooperative portfolio lease:

```bash
cargo run --offline --locked -p pauli-submit --example portfolio_status -- \
  "$CLAIM_DIR" "$LOCK_DIR" "$PORTFOLIO_ID" live
```

Use `offline` instead of `live` for simulator directories.

A blocked report exits unsuccessfully.

A clear report is only a local point-in-time diagnostic; the lease
is released when the example exits.

Actual live submission reacquires the lease and reruns all checks.

Malformed or missing evidence needs review. Do not move or remove
artifacts to make a report clear.

## Monitoring a saved acceptance

Use the original canonical HASH.attempt.json path. Its send-start and
accepted outcome siblings must agree with the approval, timestamps
and identity.

Historical inspection does not require the original approval to
remain valid today.

OfflineOnly claims cannot access Coinbase.

```bash
cargo run -p pauli-submit --features live-trading --example monitor_order -- \
  .env_dev "$ATTEMPT_FILE"
```

The monitor uses the View-only key and saved venue ID.

Authenticated portfolio, returned portfolio, client and venue IDs,
product, side, spot type, base-size units and limit configuration
must match.

Unknown or incomplete status is unresolved.

Cumulative partial size is not a new execution.

FILLED requires the full approved quantity.

A reported terminal state is not complete fill or fee reconciliation.

## Supervised cancellation

Cancellation requires separate explicit confirmation bound to the
exact accepted claim and original plan digest, expiring after 60
seconds.

The following is an actual cancellation procedure, NOT a development
or validation command:

```bash
cargo run -p pauli-submit --features live-trading --example cancel_order -- \
  --cancel-exact-saved-order .env_dev "$ATTEMPT_FILE" "$LOCK_DIR" operator
```

The interactive example observes and requests confirmation.

Under the same portfolio lease, it reloads the claim, verifies
both keys and performs a fresh targeted lookup.

Only OPEN orders with remaining quantity and no pending cancellation
may proceed. Lookup start to send must not exceed 15 seconds.

The create-new HASH.attempt.cancel-intent.json record is synchronized
before a single request targeting exactly the saved venue ID.

There are no automatic retries.

An existing intent or orphan outcome prevents another cancellation,
including after restart.

Acknowledgment is not terminal cancellation; uncertain or declined
responses still require observation.

A fill can race with cancellation.

Response classification is preserved even if persistence fails.

Repeat the read-only monitor. Reconcile fills before accounting.

Do not copy accepted claims or delete intent/outcome evidence.

## Durable observation and terminal reconciliation

`reconcile_order capture` checks the saved identity and authenticated
portfolio, reads the order, collects bounded targeted fill pages and
reads the order again.

Raw responses are retained in create-new versioned, checksummed JSON
with a 1 MiB limit.

```bash
cargo run -p pauli-submit --features live-trading --example reconcile_order -- \
  capture .env_dev "$ATTEMPT_FILE" "$EVIDENCE_FILE"
```

Set ATTEMPT_FILE to the original accepted live claim and EVIDENCE_FILE
to a new path.

A complete pagination scan is not an atomic exchange snapshot.

Repeated cursors, missing pages, foreign fills, proof-token requirements
and conflicting duplicates fail closed.

Version 2 claims retain historical units.

The explicit reconciliation interface accepts BASE_INCREMENT and
PRICE_INCREMENT only if they match the bound units exactly.

Equivalent decimal spellings are accepted.

The original minimum lot count is retained.

Legacy claims require independently trustworthy historical increments
and use minimum one journal lot. Never guess from current venue metadata.

```bash
cargo run -p pauli-submit --features live-trading --example reconcile_order -- \
  audit "$ATTEMPT_FILE" "$EVIDENCE_FILE" "$BASE_INCREMENT" "$PRICE_INCREMENT"
```

Reconciliation checks:

- Unique normalized execution lots and count.
- Limit price.
- Overfill protection.
- Sum of size times price.
- Commission sum.
- Stable order state, value, fees, count and settled fields across
  the scan.

Identical entries are deduplicated by entry ID.

Repeated trade IDs across unique entries are ambiguous.

Checked unsigned decimal arithmetic supports at most 18 fractional
places.

No silent tolerance, negative rebates or quote-sized fills.

Commission comparison does not establish fee currency, wallet
movements or accounting P&L.

Only stable, settled FILLED, CANCELLED or EXPIRED orders with all
comparisons consistent and no pending cancellation may publish
a terminal checkpoint.

FAILED is manual review.

For explicit units:

```bash
cargo run -p pauli-submit --features live-trading --example reconcile_order -- \
  publish "$ATTEMPT_FILE" "$EVIDENCE_FILE" "$BASE_INCREMENT" "$PRICE_INCREMENT" "$NEW_DIRECTORY"

cargo run -p pauli-submit --features live-trading --example reconcile_order -- \
  verify "$ATTEMPT_FILE" "$NEW_DIRECTORY"
```

The output directory must be new.

It retains:

- venue-evidence.json
- checkpoint/evidence.json
- checkpoint/journal.bin
- checkpoint/COMMITTED
- TERMINAL.json

The lifecycle baseline is reconstructed, not an original chronological
event log.

Cancelled/expired orders replay late fills after cancellation
confirmation.

Recovery rechecks the report, expected recovery input, seal, status,
lots and execution count.

Never overwrite a corrupt checkpoint.

## Durable execution completion

For version 2 accepted claims, prefer the canonical offline interface:

```bash
cargo run --offline --locked -p pauli-submit --example complete_order -- \
  publish "$ATTEMPT_FILE" "$EVIDENCE_FILE"

cargo run --offline --locked -p pauli-submit --example complete_order -- \
  record "$ATTEMPT_FILE" "$LOCK_DIR"

cargo run --offline --locked -p pauli-submit --example complete_order -- \
  verify "$ATTEMPT_FILE"
```

The canonical sibling paths are:

- HASH.attempt.terminal/
- HASH.attempt.completion.json

Publishing derives units from the approved claim and never overwrites
the checkpoint.

Noncanonical older checkpoints require review; retain them and publish
only from trustworthy original evidence and bound historical units.

Recording holds the portfolio lease, reloads the acceptance and
verifies the entire terminal checkpoint.

It binds:

- Claim identity.
- Instrument.
- Terminal manifest hash.
- Optional cancellation intent hash.
- Optional cancellation outcome hash.
- Audit.
- Completion timestamp.

Terminal evidence must begin strictly after any cancellation intent
and persisted cancellation outcome.

A missing cancellation outcome requires later complete terminal
evidence; an orphan outcome is invalid.

Completion cannot predate the end of observation.

Verification reconstructs the record against quiescent files.

Admission holds the lease across verification and the decision.

Checksums are not signatures; they cannot protect against an operator
rewriting both evidence and hashes.

Preserve the original artifacts.

Durable completion may clear the old attempt as a local blocker for
a distinct new order only.

It does not:

- Release the original client ID.
- Authorize trading.
- Establish cash or wallet reconciliation.
- Post to ferrumdesk.
- Provide authenticated riskrt approval.

## Offline validation

No new dependencies or dotenv changes are required.

```bash
cargo fmt --all

cargo check --offline --workspace --all-targets --locked

cargo test --offline --workspace --locked

cargo clippy --offline --workspace --all-targets --locked -- -D warnings

cargo check --offline -p pauli-submit --all-targets --features live-trading --locked

cargo test --offline -p pauli-submit --features live-trading --locked

cargo clippy --offline -p pauli-submit --all-targets --features live-trading --locked -- -D warnings
```

If pre-existing journal-lock tests fail in parallel, investigate and
rerun with:

```bash
cargo test --offline --workspace --locked -- --test-threads=1
```

A serial pass does not establish concurrency correctness.

Run the fictional completion lifecycle and then the restart diagnostic:

```bash
RUN_DIR=$(mktemp -d)

cargo run --offline --locked -p pauli-submit --example complete_order -- \
  demo "$RUN_DIR/completion"

cargo run --offline --locked -p pauli-submit --example portfolio_status -- \
  "$RUN_DIR/completion/claims" "$RUN_DIR/completion/locks" \
  11111111-1111-1111-1111-111111111111 offline
```

Expected:

- One simulated submission.
- CANCELLED.
- 1,000,000 recovered lots.
- Two unique fills.
- terminal_ready=true.
- Verified completion.
- Rejection of duplicate claim.
- Rejection of duplicate completion.
- admission=Completed.
- Local portfolio clear=true.

The fixture is fictional; no cancellation transport or Coinbase
credential is used.

Before a separately authorized real pilot, run live_key_check and
obtain a new passing preview and fresh operator approval.

Never run submit_approved or cancel_order as a development test.

## Remaining work

Client-ID recovery for missing/uncertain submission outcomes must
produce separately validated durable resolution before admission can
clear those states.

Declines and post-marker no-sends remain blocked.

The pilot does not implement autonomous trading, wallet accounting or
multi-leg hedge completion.

Operator approval is still local audit authorization, not authenticated
riskrt integration.

## API references

- [Get Order](https://docs.cdp.coinbase.com/api-reference/advanced-trade-api/rest-api/orders/get-order)
- [Cancel Orders](https://docs.cdp.coinbase.com/api-reference/advanced-trade-api/rest-api/orders/cancel-order)
- [List Fills](https://docs.cdp.coinbase.com/api-reference/advanced-trade-api/rest-api/orders/list-fills)
