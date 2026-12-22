# Supervised execution

See [Operations](operations.md), [Persistence](persistence.md) and
[Post-trade](pilot-posttrade.md). A real execution remains unverified.

## First pilot

One BTC-USD post-only GTC limit buy has a modeled cap of 25.00 USD
including fees. The budget API also supports ETH-USD. Approval binds
the plan digest and integer cents. Round limit notional up to cents,
then add a 1% reserve rounded up to cents. Preview commission must
stay within 1% of exact notional. The cap and available USD must each
cover both the modeled cost and preview total. Verify actual fees
after settlement.

Expiry is the earlier of draft creation plus 30 seconds and evidence
recording plus 60 seconds. Never extend an expired plan.

Venue validation checks book age up to 5 seconds, request duration
up to 10 seconds, future skew up to 2 seconds, spread up to 100 basis
points, tick alignment, historical units, price at or below bid and
account snapshot age up to 15 seconds. A failed check stops execution.

## Read-only operator sequence

Use the original checkout, its existing claims and locks, and a private
ignored .env_dev. Never replace missing live state with empty directories.
Run the key check and funded rehearsal before practicing.

    bash scripts/coinbase_pilot_key_check.sh
    bash scripts/coinbase_pilot_rehearsal.sh BTC-USD 25.00 artifacts/coinbase-live/claims artifacts/coinbase-live/locks
    python3 scripts/coinbase_pilot_timing.py --practice-only

The key check inspects trading permissions and portfolio scope.
The timing wrapper builds both examples first, then collects a fresh
View-only BTC-USD preview. Review the portfolio, client ID, exact
payload, cap, fees and expiry. Enter the displayed PRACTICE line
only after review. Stop if anything is unexpected. Never automate
operator input. Late input fails when read. The terminal may still
wait for Enter after expiry.

The original --measure-only option skips operator input. Both modes
use a single OfflineOnly draft per invocation. After any prompt the
probe takes the portfolio lease, checks permissions and history, then
runs three rounds of admission, permissions, history, account, product,
preview, cash and book checks. Final admission follows. Any approval
inside the probe stays OfflineOnly and in memory. Neither mode creates
a live approval, order claim, send marker or cancellation.

Each run retains preview.json and, on success, a report under artifacts.

| Option | Directory | Report |
| --- | --- | --- |
| --measure-only | coinbase-pilot-timing/run-* | timing.json |
| --practice-only | coinbase-pilot-practice/run-* | practice.json |

Practice input_ms measures waiting for terminal input. review_ms includes
that wait, display, draft creation and the preview recheck. timing.total_ms
covers the probe. Outer total_ms includes review and probe. remaining_ms
uses the more conservative wall and elapsed clocks. Never add input_ms
to review_ms or restart the clock between phases.

Neither measurement includes initial preview generation, trading-key
behavior, live approval persistence, switching commands, durable claim
and marker writes or submission. No measurement authorizes execution.

## Separate live decisions

A live run requires fresh evidence, the funded rehearsal and explicit
operator authorization. The prepare script in --authorize-only mode
uses pilot_authorize. It displays a separate live digest and requires
the exact budget-bound confirmation on an interactive terminal. It
rechecks the original preview before saving. Practice cannot supply
that confirmation. An approval file may already exist if reporting
or the post-save time check fails. Stop and inspect the exact run.

Submission is a separate explicit pilot_submit action. Preserve the
original approval and printed attempt path. Live validation runs before
claiming, after claiming and after the durable send marker. Each phase
checks local state, trading permissions, portfolio, history, product,
balances, preview and market. Failure to report the claim path can
leave a blocking claim. Never retry an ambiguous submission.

## Recovery

If output was lost, locate the attempt using its original approval.

    cargo run --offline --locked -p pauli-submit --example pilot_locate -- "$APPROVAL_FILE"

This validates the historical approval and matches the full claim
under the portfolio lease without renewing expiry. Never select the
newest file. Missing evidence cannot establish rejection. A marker
alone cannot prove transmission. Preserve observed responses if
persistence fails.

Follow [Post-trade](pilot-posttrade.md) to inspect, resolve uncertainty,
observe, capture, audit, publish, record and verify. A cancellation
requires its own review and confirmation. Monitor after cancellation
and reconcile any racing fills. Never repeat an ambiguous cancellation.

## Budgeted restart drill

    python3 scripts/coinbase_pilot_drill.py --offline

Isolated fictional state lives in artifacts/coinbase-pilot-drill/run-*.
Six workers exit with code 86. Timeout, decline and complete exit normally.
All nine cases must reject claim reuse.

| Case | Expected recovery |
| --- | --- |
| claim | Claim without marker stays blocked. |
| marker | Missing positive history keeps admission blocked. |
| lost-reply | Require matching history and lookup. |
| timeout | Resolve identity and preserve uncertainty. |
| decline | Preserve decline for manual review. |
| accepted | Load the accepted order and reconcile. |
| cancel | Preserve intent and reject repeat cancellation. |
| checkpoint | Recover terminal data and record completion. |
| complete | Verify existing completion without rewriting it. |

For six completions, two fresh processes must agree byte for byte.
Fictional evidence shows two fills totaling 0.01 BTC, a cancelled
remainder and 12.37795 USD including fees against a 2500-cent cap.
Some cancellations originate outside Pauli. The wrapper writes one
report per completion and summary.json last. Never copy drill records
into live state. This tests process interruption and local replay.
Power loss and wallet reconciliation remain outside the drill.

## Boundaries

TradingSession uses Ed25519, restricted HTTPS endpoints, bounded
messages, 5-second connect and 15-second request timeouts, no redirects
and no automatic retries. Keep credentials and raw responses out of
errors. History checks reject incomplete scans, duplicate identities,
authentication barriers and unknown or working statuses. Coverage is
limited to visible venue history.

The pilot CLI pins state to the build checkout. The library accepts
independent existing directories. Use a trusted stable filesystem.
Path checks cannot prevent concurrent replacement. The lease coordinates
cooperating processes only. Operator confirmation is a local audit
record. The riskrt integration accepts offline simulations only.

## Offline validation

Run from the repository root with the sibling Planck dependency available.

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

Cargo offline mode controls dependency access only. Live examples
can still reach Coinbase.
