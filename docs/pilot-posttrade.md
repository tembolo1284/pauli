# Coinbase Pilot Post-Trade Runbook

Companion to [Operations](operations.md) and
[Supervised Execution](supervised-execution.md).

Applies to the budgeted BTC-USD or ETH-USD
single-order pilot.

## 1. Scope

The first live order has not yet been established.

The funded read-only rehearsal and explicit
budgeted approval remain mandatory before
submission. This batch does not change these gates.

The new example reads previously saved claims
using the same portfolio lease.

It can query a known order and capture targeted
fills using the View-only key.

It cannot:

- Submit an order.
- Cancel an order.
- Resolve an uncertain submission identity.
- Publish a terminal checkpoint.
- Record execution completion.
- Authorize another trade.

Reports do not release reservations, change
portfolio admission, or constitute independent
wallet or accounting reconciliation.

## 2. Offline Validation

Run from the repository root:

```bash
cargo fmt --all

cargo test --offline --locked \
    -p pauli-submit \
    --test pilot_posttrade_args \
    --test pilot_posttrade_cash

cargo check --offline --locked \
    -p pauli-submit \
    --all-targets

cargo clippy --offline --locked \
    -p pauli-submit \
    --all-targets \
    -- -D warnings

cargo check --offline --locked \
    -p pauli-submit \
    --all-targets \
    --features live-trading

cargo clippy --offline --locked \
    -p pauli-submit \
    --all-targets \
    --features live-trading \
    -- -D warnings

python3 -m unittest discover \
    -s scripts/tests \
    -v

bash scripts/coinbase_pilot_posttrade_demo.sh
```

The demo creates only fictional state under
its own ignored artifact root.

Two offline recovery observations must match
byte for byte.

## 3. After a Real Submission

Use the exact original attempt filename printed
by the submission program.

Never select an attempt just because it is newest.

```bash
ATTEMPT='artifacts/coinbase-live/claims/REPLACE-WITH-EXACT.attempt.json'

python3 scripts/coinbase_pilot_posttrade.py \
    inspect "$ATTEMPT"
```

If acceptance was not durably recorded, do not
send again.

For uncertain submission with a durable send
marker, use the existing:

```text
resolve_order capture-live ATTEMPT_FILE LOCK_DIR ENV_FILE
```

interface under the original portfolio lock.

A missing history match is not proof of rejection.

Preserve printed responses if saving failed.

## 4. Observe

Only after acceptance or verified resolution:

```bash
python3 scripts/coinbase_pilot_posttrade.py \
    observe "$ATTEMPT"
```

An accepted order can remain working.

A cancellation acknowledgment is not terminal.

Neither operation establishes filled quantity.

There is no automatic polling, resubmission,
repricing, or cancellation.

## 5. Capture

After terminal status is observed, collect a
fresh bracketed fill scan:

```bash
python3 scripts/coinbase_pilot_posttrade.py \
    capture "$ATTEMPT"
```

The script prints the new diagnostic directory.

Retain the exact venue-evidence.json path.

## 6. Audit

```bash
EVIDENCE='artifacts/coinbase-pilot-posttrade/REPLACE-RUN/venue-evidence.json'

python3 scripts/coinbase_pilot_posttrade.py \
    audit "$ATTEMPT" \
    --evidence "$EVIDENCE"
```

Cash reports add reconstructed quote trade value
and commission using exact decimal arithmetic.

This is a diagnostic based on venue-reported
fields and Pauli's settlement units, not
independent wallet cash verification.

| Cash status | Meaning |
|-------------|---------|
| Provisional | Reconciliation is incomplete |
| NoApprovedCap | No historical cash-cap approval |
| WithinCap | Reconciled reported total is within the cap |
| AboveCap | Reconciled reported total exceeds the cap |

AboveCap requires investigation even when
execution reconciliation agrees.

Do not discard or suppress real executions
because the cash audit fails.

## 7. Publish and Record Completion

Only after reviewing the evidence, use the
existing offline completion interfaces.

```bash
cargo run --offline --locked \
    -p pauli-submit \
    --example complete_order -- \
    publish "$ATTEMPT" "$EVIDENCE"

cargo run --offline --locked \
    -p pauli-submit \
    --example complete_order -- \
    record \
    "$ATTEMPT" \
    artifacts/coinbase-live/locks
```

If publication succeeded but recording failed,
inspect the retained checkpoint.

Never republish over an existing directory
or edit the original claim.

If a cancellation intent exists, the final
evidence must postdate it.

## 8. Verify Completion

```bash
python3 scripts/coinbase_pilot_posttrade.py \
    verify "$ATTEMPT"
```

This verifies the canonical completion record
and reconstructed execution evidence.

Verification does not authorize another order.

Wallet reconciliation and accounting remain
separate responsibilities.

## 9. Diagnostic Retention

Every wrapper invocation creates a fresh directory
containing stdout, stderr, and a file-hash manifest.

Capture also retains venue evidence.

| Exit code | Meaning |
|-----------|---------|
| 0 | Requested diagnostic succeeded |
| 3 | Audit or verification requires operator review |
| Other | Diagnostic failed |

Successful inspection does not mean that
execution is complete.

No failure authorizes resubmission.

To verify diagnostic files without API access:

```bash
PYTHONPATH=scripts python3 -c \
    'import sys; from pilot_posttrade_manifest import verify; print(verify(sys.argv[1]))' \
    artifacts/coinbase-pilot-posttrade/REPLACE-RUN
```

These hashes help detect accidental corruption,
not a malicious local rewrite.

Canonical claims, resolution, terminal and
completion records remain authoritative.

Keep diagnostics outside claims and lock
directories.

Never add them or credentials to Git.

## 10. Integration Boundaries

Pauli is responsible for durable execution
and execution reconciliation.

riskrt is responsible for risk reservations,
limits, and exposure management.

ferrumdesk is responsible for trade capture,
cash accounting, positions, and accounting
reconciliation.

Dirac is responsible for strategy decisions
and generation of order proposals.

Execution completion alone does not establish
completion of these other responsibilities.
