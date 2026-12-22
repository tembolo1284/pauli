# Supervised execution

See [Operations](operations.md), [Persistence](persistence.md) and
[Post-trade](pilot-posttrade.md). A real execution remains unverified.

## Scope

The first pilot is one BTC-USD post-only GTC limit buy with a 25.00 USD
modeled cap including fees. Round notional up to cents and add a 1%
reserve rounded up to cents. Preview commission must stay within 1%
of exact notional. Available USD and the cap must each cover the
modeled cost and preview total. Verify actual fees after settlement.

Approval binds the exact plan digest and integer cents. Expiry is the
earlier of draft creation plus 30 seconds and preview recording plus
60 seconds. Never extend it. Venue limits include 5 seconds of book age,
10 seconds of request duration, 2 seconds of future skew, 100 basis
points of spread and 15 seconds of snapshot age. Check historical units,
tick alignment and a buy limit at or below bid.

## Read-only checks

Use the original checkout, existing claims and locks, and private ignored
.env_dev. Never replace missing live state with empty directories.

    bash scripts/coinbase_pilot_key_check.sh
    bash scripts/coinbase_pilot_rehearsal.sh BTC-USD 25.00 artifacts/coinbase-live/claims artifacts/coinbase-live/locks
    python3 scripts/coinbase_pilot_timing.py --practice-only
    python3 scripts/coinbase_pilot_wallet.py baseline

Review the exact payload, portfolio, cap, fees and expiry before entering
the PRACTICE line. Late input fails when read. Never automate confirmation.
--measure-only skips input. Both modes use one OfflineOnly draft and three
View-only validation rounds under the portfolio lease. No live approval,
order claim, send marker or cancellation is created.

Reports live in artifacts/coinbase-pilot-practice/run-*/practice.json
and artifacts/coinbase-pilot-timing/run-*/timing.json. Practice review_ms
includes input_ms. Outer total_ms includes review and the probe. The
remaining window uses conservative wall and elapsed times. Preview
generation, live approval persistence, command switching, trading-key
behavior, claim and marker writes and transmission are excluded.

## Wallet evidence

Baseline creates a fresh preview and before.json under a new private
artifacts/coinbase-pilot-wallet/run-* directory. It requires one active,
ready USD account and one active, ready BTC account in the View-only
portfolio. A missing account is unknown. Never substitute zero.

Use this batch for a read-only baseline test. Stop there. A future pilot
must collect a new baseline and use its exact preview for authorization.
The existing prepare script generates a different preview. Its approval
cannot be paired with this baseline. Wallet diagnostics do not gate
existing submission commands.

After verified execution completion only, use the exact wallet run,
original attempt and printed observation directory.

    python3 scripts/coinbase_pilot_wallet.py after "$RUN" "$ATTEMPT"
    python3 scripts/coinbase_pilot_wallet.py verify "$OBSERVATION" "$ATTEMPT"

After saves after.json in a new observation-* directory and records
wallet.json. If interrupted after capture but before report creation,
use audit instead of verify with the same arguments. Both audit and
verify run offline. Never overwrite observations or reports.

Compare available plus held balances. Expected BTC credit equals
recovered lots times the historical increment. Expected USD debit
equals fill value plus USD commission. Unexplained equals observed
minus expected. Any residual, nonzero hold or cap breach requires
review. Exit 3 preserves that result. Exit 0 on verification indicates
an exact match. Other failures are inconclusive.

Reads are sequential. Transfers, other orders, fee currency, rounding
and delayed balances can affect results. Investigate discrepancies
without rewriting history. Matching net movements cannot prove their
cause. Checksums detect accidental changes on trusted storage.

## Authorization and recovery

Live approval requires fresh evidence, a funded rehearsal, explicit
terminal confirmation and a separate live digest. Recheck the preview
before saving. A post-save failure can leave an approval on disk.
Submission is a separate operator decision. Live validation checks
admission, permissions, portfolio, history, product, balances, preview
and market before claiming, after claiming and after the durable marker.

Retain the approval and printed claim path. If output was lost, use

    cargo run --offline --locked -p pauli-submit --example pilot_locate -- "$APPROVAL_FILE"

Missing evidence cannot establish rejection. A marker cannot prove
transmission. Preserve observed responses. Never retry an ambiguous
submission or cancellation. Follow [Post-trade](pilot-posttrade.md)
for identity resolution, monitoring, fill capture, audit, publication,
completion and verification. Cancellation needs separate confirmation.
Reconcile racing fills even after acknowledgment.

The lease coordinates cooperating processes only. Keep state paths
stable. TradingSession uses Ed25519, restricted HTTPS endpoints, bounded
messages, 5-second connect and 15-second request timeouts, no redirects
and no automatic retries. History coverage is limited to visible orders.
Production riskrt authorization remains unverified.

## Offline validation

Run with the sibling Planck dependency available.

    cargo fmt --all -- --check
    cargo check --offline --workspace --all-targets --locked
    cargo test --offline --workspace --locked
    cargo clippy --offline --workspace --all-targets --locked -- -D warnings
    cargo check --offline -p pauli-submit --features live-trading --all-targets --locked
    cargo test --offline -p pauli-submit --features live-trading --locked
    cargo clippy --offline -p pauli-submit --features live-trading --all-targets --locked -- -D warnings
    python3 -m unittest discover -s scripts/tests
    bash scripts/coinbase_pilot_posttrade_demo.sh
    python3 scripts/coinbase_pilot_drill.py --offline

The drill isolates nine fictional cases. Claim, marker and decline
stay blocked. Lost reply, timeout, acceptance, cancellation, checkpoint
and normal completion must verify twice. All reject claim reuse.
Never copy drill state into live directories. The drill tests process
interruption and local recovery. Cargo offline mode alone cannot
prevent network access by a running example.
