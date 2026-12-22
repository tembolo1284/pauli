# Execution Evidence Export

A proposed offline contract between Pauli
and downstream consumers.

This does not implement a ferrumdesk importer,
accounting posting, risk reservation release,
or permission to trade.

## 1. Authority

The only source is an original accepted or resolved
claim with a recoverable terminal checkpoint and
completion record.

The export adapter takes the original portfolio
lease and re-runs existing completion and terminal
verification.

Historical approval expiry does not invalidate
a completed order.

The JSON file is a derivative, not authoritative
venue evidence.

Its SHA-256 hashes detect corruption, not an
attacker able to rewrite the source or export.

## 2. Interface

From the repository root, after a real execution
has actually completed and its canonical
completion is verified:

```bash
ATTEMPT='artifacts/coinbase-live/claims/REPLACE-WITH-EXACT.attempt.json'

LOCKS='artifacts/coinbase-live/locks'

mkdir -p artifacts/coinbase-execution-exports

cargo run --offline --locked \
    -p pauli-submit \
    --example execution_export -- \
    export \
    "$ATTEMPT" \
    "$LOCKS" \
    artifacts/coinbase-execution-exports/export.json

cargo run --offline --locked \
    -p pauli-submit \
    --example execution_export -- \
    verify \
    "$ATTEMPT" \
    "$LOCKS" \
    artifacts/coinbase-execution-exports/export.json

python3 scripts/inspect_execution_exports.py \
    --mode SupervisedLive \
    artifacts/coinbase-execution-exports/export.json
```

Select a unique file for each order.

Never overwrite an export, claim, or canonical
checkpoint.

Do not use a new lock directory.

Keep all artifacts private and ignored by Git.

These commands require no API credentials.

The verification command reconstructs the source.

The Python consumer verifies the format and
internal consistency only, not source provenance.

## 3. Schema Version 1

The envelope contains:

- Schema identifier.
- Body SHA-256.
- Export body.

The body contains:

- Explicit OfflineOnly or SupervisedLive mode.
- Venue identity.
- Portfolio identity.
- Product identity.
- Client order identity.
- Venue order identity.
- Plan digest.
- Original file hashes.
- Requested base quantity.
- Limit price.
- Historical instrument units.
- Stable export identifier.
- Stable execution identifiers.
- Terminal order status.
- Reconciled execution totals.

Each execution contains:

- Stable execution identifier.
- Original entry identifier.
- Original trade identifier.
- Original trade timestamp.
- Exact base quantity.
- Exact quote-per-base price.
- Exact gross quote value.
- Reported commission.
- Commission denomination, currently null.

Execution rows are sorted by entry ID,
not by chronology.

SHA-256 identifiers hash compact sorted-key
JSON UTF-8.

The body hash uses the same representation.

No floating-point numbers occur in amount fields.

The supported cash and quantity scale is
18 decimal places with checked arithmetic.

## 4. Execution Mode Isolation

The consumer requires an explicit mode.

Supported modes:

| Mode | Meaning |
|------|---------|
| OfflineOnly | Fictional or simulated execution |
| SupervisedLive | Saved supervised live execution |

Paper state must never be introduced into
a live accounting pipeline.

A mode mismatch rejects the export.

Execution and export identifiers incorporate
the execution mode.

## 5. Deduplication

An identical export ID and body is counted
once in a diagnostic batch.

The same export ID with changed content
blocks the batch.

Conflicting client ID, venue order ID, or
venue fill entry identity within the same
portfolio blocks the batch.

The batch summary is not a persistent
idempotency ledger.

Separate runs do not share a durable
consumer index.

Groups are isolated by venue, portfolio
and product.

Gross quote and filled base are aggregated
exactly.

Commission amounts remain attached to
individual exports because fee denomination
is not independently established.

## 6. Offline Verification

```bash
cargo test --offline --locked \
    -p pauli-submit \
    --example execution_export

python3 -m unittest discover \
    -s scripts/tests \
    -v

bash scripts/coinbase_execution_export_demo.sh
```

The fictional demonstration:

1. Creates a simulated execution.
2. Reconstructs its terminal checkpoint.
3. Verifies the durable completion.
4. Publishes an execution export.
5. Independently reconstructs the same export.
6. Compares both exports byte for byte.
7. Verifies the first export against canonical state.
8. Validates both exports independently in Python.
9. Counts the underlying execution only once.

No API credentials or live order requests
are required.

## 7. Downstream Integration

ferrumdesk must establish:

- Account mapping.
- Portfolio mapping.
- Fee denomination.
- Wallet balances.
- Durable consumer idempotency.
- Accounting acceptance.

These are prerequisites to posting cash
or positions.

An explicit importer and persistent receipt
protocol remain future work.

riskrt must independently reconcile the
associated reservation.

Dirac must not interpret an execution export
as a new strategy decision.

ferrumquant can consume verified executions
as valuation and attribution inputs once the
appropriate integration contract is established.

Never derive a new execution authorization
from this export.
