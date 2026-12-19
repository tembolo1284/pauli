# Supervised execution

## Scope and modes

Pauli provides durable, supervised execution for Coinbase spot orders.

Default builds support planning, simulation and read-only workflows.
The live-trading feature compiles the live adapters.

| Example | Operation |
|---|---|
| operator_plan | Local approval |
| supervised_transport | Offline simulation |
| live_key_check | Read-only credential verification |
| submit_approved | Live order submission |
| monitor_order | Read-only monitoring |
| cancel_order | Supervised live cancellation |
| resolve_order | Uncertain submission recovery |
| reconcile_order | Execution reconciliation |
| complete_order | Durable terminal completion |
| portfolio_status | Offline portfolio admission |
| recovery_demo | Offline timeout recovery |

The initial pilot supports post-only USD spot buys of BTC, ETH or SOL
with limit notional between $1 and $25, excluding fees.

The configured fee reserve is 1% of limit notional. This is a modeling
assumption, not a guarantee of actual venue commissions.

A successful test, preview, recovery or admission report does not
constitute authorization to trade.

## Architecture

    Dirac
      |
      | Trade proposal
      v
    ferrumquant
      |
      | Valuation and quantity determination
      v
    riskrt
      |
      | Risk approval and reservation
      v
    Pauli
      |
      | Supervised execution
      v
    Coinbase
      |
      | Order and fill observations
      v
    Pauli reconciliation
      |
      | Verified terminal execution
      v
    riskrt / ferrumdesk

Authenticated riskrt approval, durable reservation integration and
ferrumdesk accounting remain separate integration milestones.

The current operator approval is supervised local authorization,
not an authenticated riskrt decision.

## Credentials

Keep the View-only and View+Trade (no Transfer) Ed25519 key pairs
in the selected dotenv file:

    COINBASE_API_KEY_NAME
    COINBASE_API_SECRET
    COINBASE_TRADING_API_KEY_NAME
    COINBASE_TRADING_API_SECRET

Both credential pairs must target the approved portfolio.

Never expose credential values. Rotate genuine credentials previously
exposed.

The read-only key is used for observations, preflight, previews and
uncertain-submission recovery.

The trading key is used only for explicitly supervised order creation
and cancellation, and for checking its permissions.

## Portfolio ownership

All cooperating Pauli processes must use the same durable claim
and portfolio-lock directories.

Never delete or replace lock files while processes are running.

Keep fictional demonstrations separate from live claim directories.
Creating an empty claim directory does not resolve previously
submitted or uncertain orders.

External applications and manual account activity do not participate
in Pauli's cooperative portfolio locks.

## Approval and final validation

A SupervisedLive approval binds:

- The exact Coinbase order payload.
- Portfolio identity.
- Client order identity.
- Intent fingerprint and preview evidence.
- Plan digest.
- Expiration time.
- Explicit operator confirmation.

Version 2 plans also bind historical execution units:

- Base increment.
- Price increment.
- Minimum lot count.
- Approved quantity lots and price ticks.

Legacy plans lacking those units remain historically inspectable
but cannot be sent live.

Before transmission, Pauli requires:

- Matching View-only and trading-key portfolio scopes.
- Required permissions without Transfer permission.
- Completion-aware local portfolio admission.
- No existing open destination orders.
- Current product availability.
- Exact historical increments and rounded-up minimum lot count.
- Fresh balances and book observations.
- Clean venue preview.
- Sufficient USD including the configured fee reserve.
- Commission estimate within the configured reserve.
- A valid, unexpired approval of the unchanged payload.

Changed increments, stale observations, insufficient funds,
excess commission or a non-passive limit block execution.

Pauli does not automatically reprice approved orders.

## Durable submission

The portfolio lease remains held through validation, claim creation,
transport invocation and submission outcome persistence.

The order lifecycle is:

    Approved plan
        |
        v
    Durable one-send claim
        |
        v
    Durable send-start marker
        |
        v
    Single transport invocation
        |
        +---- Accepted
        |
        +---- Declined
        |
        +---- Uncertain

The claim and send-start marker must be synchronized before the
transport is permitted to invoke Coinbase order creation.

Automatic client retries and redirects are disabled.

An accepted submission does not imply a fill.

An absent or uncertain response does not prove the order was not sent.

A classified observed response is retained in the execution receipt
even when subsequent outcome persistence fails.

Existing claims must never be deleted to enable another attempt.

A new order requires a distinct client order ID and fresh approval.

## Durable attempt artifacts

Attempt artifacts are siblings under the durable claim directory.

| Artifact | Purpose |
|---|---|
| HASH.attempt.json | Original claim and approved payload |
| HASH.attempt.started.json | Durable send-start marker |
| HASH.attempt.outcome.json | Classified submission outcome |
| HASH.attempt.resolution.json | Positive recovered order identity |
| HASH.attempt.cancel-intent.json | Durable cancellation intent |
| HASH.attempt.cancel-outcome.json | Classified cancellation outcome |
| HASH.attempt.terminal/ | Verified terminal checkpoint |
| HASH.attempt.completion.json | Durable execution completion |

All evidence remains associated with the original canonical claim.

Resolution records do not replace uncertain submission outcomes.

Checksums detect accidental modification. They are not signatures
and cannot protect against an operator rewriting the entire
evidence directory and recomputing its checksums.

## Completion-aware local admission

Under the portfolio lease, Pauli scans durable attempt artifacts.

Historical approval, scope and filename are validated before applying
portfolio filtering.

The scan is bounded to 100,000 directory entries and 10,000 attempt
scopes.

Invalid filenames, nonregular records, orphan siblings, unexpected
artifact types and duplicate destination IDs fail closed.

Different valid portfolio claims are isolated. Corruption that
prevents proving a claim's identity blocks the scan.

| Prior distinct claim | Local admission |
|---|---|
| No-send recorded without marker or extra evidence | Clear |
| Claim only | Blocked |
| Send marker with missing outcome | Blocked |
| Uncertain without verified resolution | Blocked |
| Declined | Blocked |
| No-send recorded after marker | Blocked |
| Accepted without verified completion | Blocked |
| Recovered identity without verified completion | Blocked |
| Accepted or recovered with verified completion | Clear |
| Wrong execution mode | Blocked |

A terminal checkpoint alone is insufficient.

Completion is reconstructed from the original claim, checkpoint
and cancellation evidence on every admission scan.

There is no cached completion success flag.

The same client order ID remains blocked regardless of completion.

The live validator distinguishes its current invocation phases:

1. Before claim creation.
2. After creating its exact claim.
3. After persisting its send-start marker.

Only the current invocation may pass its own intermediate phases.
A restarted process enters through the new-attempt admission gate.

Offline diagnostic:

```bash
cargo run --offline --locked \
    -p pauli-submit \
    --example portfolio_status -- \
    "$CLAIM_DIR" "$LOCK_DIR" "$PORTFOLIO_ID" live
```

Use offline instead of live for simulator directories.

A clear report is a local point-in-time diagnostic, not authorization.
The actual live submission reacquires the lease and repeats its checks.

## Uncertain submission recovery

Eligible original attempt states:

- SendStartedOutcomeMissing.
- UncertainRecorded with valid send-start marker.

A claim-only record, direct acceptance, decline or post-marker no-send
cannot enter this recovery path.

Recovery is based on a positive client order ID match.

    Uncertain submission
        |
        v
    Acquire portfolio lease
        |
        v
    Verify historical attempt
        |
        v
    Verify View-only credentials
        |
        v
    Collect bounded order history
        |
        v
    Find unique client ID match
        |
        v
    Targeted venue order lookup
        |
        v
    Verify exact approved identity
        |
        v
    Persist resolution record

The targeted lookup must match:

- Authenticated portfolio.
- Destination order ID.
- Original client order ID.
- Product.
- Buy side.
- Spot product type.
- Base-sized post-only GTC limit configuration.
- Exact approved base quantity and limit price.

The authenticated portfolio is checked before and after collection.

Pagination is bounded to:

- 100 pages.
- 10,000 order records.
- 1 MiB of serialized page evidence.

The complete persisted envelope is also limited to 1 MiB.

Repeated cursors, missing pages, conflicting duplicate observations,
ambiguous matches and additional proof requirements fail closed.

A complete pagination scan is not an atomic exchange snapshot.

No matching client ID is not proof that an order was never created.

Never automatically resubmit an uncertain order.

For an actual uncertain SupervisedLive attempt only:

```bash
cargo run --offline --locked \
    -p pauli-submit \
    --features live-trading \
    --example resolve_order -- \
    capture-live "$ATTEMPT_FILE" "$LOCK_DIR" .env_dev
```

This operation uses read-only GET requests.

It does not submit or cancel orders.

If positive identity verification succeeds, the resolution is
persisted using create-new semantics.

The resolution binds:

- Historical claim checksum.
- Send-marker checksum.
- Original outcome checksum, if present.
- Original attempt state.
- Execution mode.
- Observation timestamps.
- Search pages.
- Targeted venue observation.
- Recovered venue identity.

Verify an existing resolution offline:

```bash
cargo run --offline --locked \
    -p pauli-submit \
    --example resolve_order -- \
    verify "$ATTEMPT_FILE" "$LOCK_DIR"
```

Do not overwrite existing resolution evidence.

Read-only observation may be repeated under supervision when no
resolution exists, but no submission is retried.

The original uncertain outcome remains unchanged.

A verified resolution creates a monitorable target. It does not prove
a fill, cancellation or terminal completion.

Offline fictional evidence cannot be recorded for live claims.

Subsequent monitoring and terminal evidence bind the resolution
checksum as part of the recovered target identity.

## Historical monitoring

Monitoring accepts either:

- A validated original accepted outcome.
- A validated positive recovery resolution.

Always provide the original HASH.attempt.json path, not the outcome
or resolution record.

Historical monitoring does not require the original approval to
remain valid today.

OfflineOnly claims cannot access Coinbase.

```bash
cargo run -p pauli-submit \
    --features live-trading \
    --example monitor_order -- \
    .env_dev "$ATTEMPT_FILE"
```

The monitor validates portfolio, product, client order ID, venue
order ID, side, base quantity, price and original order configuration.

Cumulative filled size is not an incremental execution.

FILLED requires the full approved quantity.

Unknown or incomplete observations remain unresolved.

A reported terminal status is not sufficient for execution completion.

## Supervised cancellation

Cancellation requires separate explicit operator confirmation bound
to the exact saved order and original plan digest.

The cancellation approval expires after 60 seconds.

The following example can transmit an actual cancellation request.
It must not be used as a development or validation command.

```bash
cargo run -p pauli-submit \
    --features live-trading \
    --example cancel_order -- \
    --cancel-exact-saved-order \
    .env_dev "$ATTEMPT_FILE" "$LOCK_DIR" operator
```

Under the same portfolio lease, Pauli:

1. Reloads the saved order target.
2. Verifies credential permissions and portfolio agreement.
3. Performs a fresh targeted order lookup.
4. Requires an OPEN order with remaining quantity.
5. Rejects pending cancellation.
6. Persists the cancellation intent before transmission.
7. Makes one cancellation request for the exact saved order.

Lookup start to cancellation transmission must not exceed 15 seconds.

A surviving cancellation intent or orphan outcome prevents
another cancellation attempt.

Cancellation acknowledgment is not terminal cancellation.

Fills can race with cancellation.

An uncertain cancellation response must be resolved through later
observation, not automatic retry.

## Durable venue observation

Capture terminal reconciliation evidence:

```bash
cargo run -p pauli-submit \
    --features live-trading \
    --example reconcile_order -- \
    capture .env_dev "$ATTEMPT_FILE" "$EVIDENCE_FILE"
```

The capture reads the order, collects bounded targeted fill pages,
then reads the order again.

The resulting create-new evidence envelope is versioned and
checksummed, with a 1 MiB file limit.

Order observations bracket fill collection.

Repeated cursors, missing pages, foreign fills, conflicting
duplicates and additional authentication requirements fail closed.

This is not an atomic exchange snapshot.

## Terminal execution reconciliation

Reconciliation verifies:

- Saved order identity.
- Historical base and price increments.
- Unique execution entries and trade identifiers.
- Exact normalized execution quantities.
- Limit-price constraints.
- Cumulative fill quantity and execution count.
- Sum of execution size multiplied by price.
- Sum of execution commissions.
- Stable status, size, value, fees and count.
- Settled state.
- Absence of pending cancellation.

Identical fill entries are deduplicated by entry ID.

Conflicting duplicates or repeated trade IDs across unique entries
block terminal publication.

Checked unsigned decimal arithmetic is used. No floating-point
tolerances, negative commission rebates or quote-sized fills are
silently accepted.

Only stable, settled FILLED, CANCELLED or EXPIRED observations with
consistent evidence may publish a terminal checkpoint.

FAILED remains subject to manual review.

Commission reconciliation does not establish fee currency, wallet
movements or accounting P&L.

Version 2 claims retain approved historical execution units.

Legacy claims require independently trusted historical increments;
never derive old execution units from current venue metadata.

For explicit-unit auditing:

```bash
cargo run -p pauli-submit \
    --features live-trading \
    --example reconcile_order -- \
    audit "$ATTEMPT_FILE" "$EVIDENCE_FILE" \
    "$BASE_INCREMENT" "$PRICE_INCREMENT"
```

Explicit increments must agree with bound historical units when
available. Equivalent decimal spellings are accepted.

Explicit-unit terminal publication and verification:

```bash
cargo run -p pauli-submit \
    --features live-trading \
    --example reconcile_order -- \
    publish "$ATTEMPT_FILE" "$EVIDENCE_FILE" \
    "$BASE_INCREMENT" "$PRICE_INCREMENT" "$NEW_DIRECTORY"

cargo run -p pauli-submit \
    --features live-trading \
    --example reconcile_order -- \
    verify "$ATTEMPT_FILE" "$NEW_DIRECTORY"
```

The output directory must be new.

It contains:

    venue-evidence.json
    checkpoint/evidence.json
    checkpoint/journal.bin
    checkpoint/COMMITTED
    TERMINAL.json

The replay lifecycle is a reconstructed baseline, not an original
chronological venue event log.

For cancelled or expired orders, late fills are replayed after
cancellation confirmation.

Checkpoint recovery rechecks the report, expected recovery input,
seal, status, lot quantities and execution count.

Never overwrite damaged checkpoint evidence.

## Durable execution completion

For version 2 accepted or recovered orders, prefer the canonical
offline interface.

Publish the terminal checkpoint:

```bash
cargo run --offline --locked \
    -p pauli-submit \
    --example complete_order -- \
    publish "$ATTEMPT_FILE" "$EVIDENCE_FILE"
```

Record verified completion:

```bash
cargo run --offline --locked \
    -p pauli-submit \
    --example complete_order -- \
    record "$ATTEMPT_FILE" "$LOCK_DIR"
```

Verify completion:

```bash
cargo run --offline --locked \
    -p pauli-submit \
    --example complete_order -- \
    verify "$ATTEMPT_FILE"
```

The canonical sibling paths are:

    HASH.attempt.terminal/
    HASH.attempt.completion.json

Publishing derives execution units from the approved claim and
never overwrites an existing checkpoint.

Noncanonical older checkpoints require review.

Recording completion holds the portfolio lease, reloads the saved
order target and verifies the complete terminal checkpoint.

The record binds the claim identity, historical instrument,
resolution checksum when recovered, terminal manifest checksum,
optional cancellation intent and outcome checksums, audit and timestamp.

Terminal observation must begin strictly after any recorded
cancellation intent and cancellation outcome.

A missing cancellation outcome requires later complete terminal
evidence. An orphan cancellation outcome is invalid.

Completion cannot predate the end of the terminal observation.

Verification reconstructs the completion record against quiescent files.

Admission holds the portfolio lease across verification and decision.

Execution completion may clear an old attempt as a local blocker for
a distinct new order only.

It does not release the original client order ID, authorize trading,
establish wallet reconciliation or perform downstream accounting.

## Offline validation

No new dependencies or dotenv changes are required.

```bash
cargo fmt --all

cargo check --offline \
    --workspace --all-targets --locked

cargo test --offline \
    --workspace --locked

cargo clippy --offline \
    --workspace --all-targets --locked \
    -- -D warnings
```

Live-feature compilation and testing:

```bash
cargo check --offline \
    -p pauli-submit \
    --all-targets \
    --features live-trading \
    --locked

cargo test --offline \
    -p pauli-submit \
    --features live-trading \
    --locked

cargo clippy --offline \
    -p pauli-submit \
    --all-targets \
    --features live-trading \
    --locked \
    -- -D warnings
```

If pre-existing journal-lock tests fail in parallel, investigate and
rerun with --test-threads=1. A serial pass does not establish
concurrency correctness.

## Offline completion demonstration

```bash
RUN_DIR=$(mktemp -d)

cargo run --offline --locked \
    -p pauli-submit \
    --example complete_order -- \
    demo "$RUN_DIR/completion"

cargo run --offline --locked \
    -p pauli-submit \
    --example portfolio_status -- \
    "$RUN_DIR/completion/claims" \
    "$RUN_DIR/completion/locks" \
    11111111-1111-1111-1111-111111111111 \
    offline
```

Expected:

- One simulated submission.
- CANCELLED terminal status.
- 1,000,000 recovered lots.
- Two unique executions.
- Verified durable completion.
- Duplicate claim and completion rejected.
- Local portfolio admission clear.

The fixture is fictional. No cancellation transport or Coinbase
credential is used.

## Offline uncertain-submission demonstration

```bash
RUN_DIR=$(mktemp -d)

cargo run --offline --locked \
    -p pauli-submit \
    --example recovery_demo -- \
    "$RUN_DIR/recovery"
```

The demonstration performs:

1. Fictional operator approval.
2. Durable claim and send-start marker.
3. One simulated timeout.
4. Local admission rejection for another order.
5. Simulated process restart.
6. Positive order identity recovery.
7. Continued admission rejection.
8. Terminal fill reconciliation.
9. Durable completion.
10. Local admission of a distinct client ID.

The second order is not submitted.

The original client ID remains permanently protected against reuse.

Verify the recovered evidence independently:

```bash
ATTEMPT_FILE=$(find "$RUN_DIR/recovery/claims" \
    -maxdepth 1 -type f \
    -name '*.attempt.json' \
    -print -quit)

cargo run --offline --locked \
    -p pauli-submit \
    --example resolve_order -- \
    verify "$ATTEMPT_FILE" "$RUN_DIR/recovery/locks"
```

Inspect portfolio admission:

```bash
cargo run --offline --locked \
    -p pauli-submit \
    --example portfolio_status -- \
    "$RUN_DIR/recovery/claims" \
    "$RUN_DIR/recovery/locks" \
    11111111-1111-1111-1111-111111111111 \
    offline
```

The original uncertain outcome remains preserved throughout.

## Pilot readiness

Before a separately authorized real pilot:

- Complete all offline validation.
- Complete the uncertain-submission recovery demonstration.
- Confirm any previously exposed credentials have been rotated.
- Verify both key scopes and permissions.
- Confirm sufficient available USD including the fee reserve.
- Confirm current product availability and constraints.
- Confirm no unresolved local attempts or existing open orders.
- Obtain fresh passing local preflight and venue preview.
- Integrate independent risk approval and durable reservation.
- Obtain fresh explicit operator confirmation.
- Repeat live final validation.

Read-only credential verification:

```bash
cargo run --offline --locked \
    -p pauli-submit \
    --features live-trading \
    --example live_key_check -- .env_dev
```

Public product metadata:

```bash
cargo run --offline --locked \
    -p pauli-coinbase \
    --example public_product -- BTC-USD
```

Neither operation creates an order.

The existing market_preview example accepts base quantity lots,
not a directly specified USD budget.

Quantity must be calculated from a fresh observed price and exact
product increment, rounded downward.

If the budget includes fees, leave room for the modeled reserve
and venue commission estimate instead of using the entire budget
as limit notional.

Do not run submit_approved or cancel_order as development tests.

## Remaining milestones

- Dollar-budget-based order sizing and preview.
- Authenticated riskrt approval integration.
- Durable cash and inventory reservation integration.
- Reservation consumption and terminal reconciliation.
- Separate verification of live read-only venue recovery.
- Separately authorized supervised spot pilot.
- Downstream ferrumdesk accounting.
- Multi-leg execution and hedge completion.

Positive identity recovery for uncertain submissions is implemented.

Offline integration tests cover the recovery-to-completion path.
The authenticated recovery collector has not yet been validated
against an actual uncertain venue order.

Declines and post-marker no-sends remain blocked.

No-match history responses never clear uncertain attempts.

Autonomous trading and multi-leg execution remain outside the
scope of the initial pilot.

## Coinbase API references

- Get Order:
  https://docs.cdp.coinbase.com/api-reference/advanced-trade-api/rest-api/orders/get-order

- Cancel Orders:
  https://docs.cdp.coinbase.com/api-reference/advanced-trade-api/rest-api/orders/cancel-order

- List Fills:
  https://docs.cdp.coinbase.com/api-reference/advanced-trade-api/rest-api/orders/list-fills
