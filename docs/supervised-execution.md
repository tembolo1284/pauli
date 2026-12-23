# Supervised BTC-USD execution

See [Operations](operations.md), [Persistence](persistence.md) and
[Post-trade](pilot-posttrade.md). Real execution remains unverified.

## Two-command practice

Use an interactive terminal in the original checkout with the existing
ignored credentials, claims and locks. Start a new run.

    python3 scripts/coinbase_pilot_session.py practice-start

This builds first, captures a new preview and wallet baseline, checks
trading-key permissions and portfolio scope, then rehearses with the
View-only key. Review the exact payload, modeled cost and deadline.
Enter the displayed PRACTICE ONE ORDER line. The first process writes
practice-handoff.json and prints the complete practice-finish command.

Run that printed command from the same checkout. Check the run name
against the first display. The second process reopens the same offline
review and creates practice-resume.json exclusively before prompting.
Review the payload again and enter the displayed PRACTICE SEND line.
It rechecks the wallet and performs three View-only venue rounds.
Success writes practice.json and prints SPLIT PRACTICE PASSED.

Neither step issues live approval, claims an order, submits or cancels.
If interrupted, expired or unsuccessful, preserve the run and start a
fresh practice. Never delete markers or automate either confirmation.

The original deadline spans both commands. Use a stable system clock.
The gap between processes uses wall time. Each process also checks
monotonic elapsed time. Read the top-level timing fields in milliseconds.

- setup_ms includes the draft, baseline verification and key check.
- handoff_ms runs from preparing the first record through the second
  Rust entry, including persistence, shell time and process startup.
- total_ms includes both inputs and the gap. remaining_ms is measured
  just before saving the result. Nested timing covers final checks only.

Initial preview and wallet capture, real claim and send-marker writes,
live submission and the response are outside these measurements.

## Post-only price rejection

PREVIEW_INVALID_LIMIT_PRICE_POST_ONLY stops the run. Preserve its files.
Never remove post-only, change a reviewed price or reuse a consumed run.
For a separate timing experiment, start with a wider initial offset.

    python3 scripts/coinbase_pilot_session.py practice-start --offset-bps 15

The session wrapper accepts 5 to 50 whole basis points on practice-start.
The default is 5. The offset applies to the initial bid. The preview
sizes a new order under the same cap. Use the printed finish command
unchanged. A wider offset can still become marketable. A pass at 15
does not validate the default at 5 or establish live readiness.

Keep live execution on hold while backward wall-clock steps remain
unresolved. A step between processes can distort the measured gap.

## Read-only integrated practice

From the original checkout with existing claims, locks and private
ignored .env_dev, run the following in an interactive terminal.

    python3 scripts/coinbase_pilot_session.py practice

The wrapper builds first and creates one new wallet run. It captures a
fresh market preview, USD and BTC balances, then runs the funded rehearsal
against that preview. All further venue previews validate the same order.
Review the payload, account scope, modeled cap, fees and deadline. Enter
the displayed PRACTICE ONE ORDER line, then the PRACTICE SEND line only
after reviewing the second display. Never automate operator input.

Practice rechecks both accounts and performs three View-only validation
rounds. It writes practice.json in artifacts/coinbase-pilot-wallet/run-*.
It cannot authorize, submit or cancel. A practice run cannot become a
live session. Late input fails when read. Never rush to beat expiry.

Total time includes rehearsal, both prompts, wallet recheck and validation.
It excludes the initial preview and baseline, trading-key inspection,
switching commands, live persistence and submission. The first and
second input times are already included in the total.

## Independent diagnostics

    bash scripts/coinbase_pilot_key_check.sh
    bash scripts/coinbase_pilot_rehearsal.sh BTC-USD 25.00 artifacts/coinbase-live/claims artifacts/coinbase-live/locks
    python3 scripts/coinbase_pilot_timing.py --measure-only
    python3 scripts/coinbase_pilot_timing.py --practice-only
    python3 scripts/coinbase_pilot_wallet.py baseline

Each preview-producing diagnostic has its own evidence. Do not combine
runs. The original timing options measure three checks without or with
one prompt. The older prepare script creates a different preview. Keep
standalone approval and submission examples separate from this procedure.

## Policy

One BTC-USD post-only GTC limit buy with a 25.00 USD modeled cap including
fees. Round notional up to cents and add a 1% reserve rounded up to cents.
Preview commission must stay within 1% of exact notional. Available USD
and the cap must cover both modeled cost and preview total.

Expiry is the earlier of draft creation plus 30 seconds and evidence
recording plus 60 seconds. The baseline must finish within 15 seconds
before draft creation. Any nonzero hold, account change or balance
movement at the final wallet recheck stops the session.

Venue limits include 5 seconds of book age, 10 seconds of request duration,
2 seconds of future skew, 100 basis points of spread and 15 seconds of
snapshot age. Check historical units, tick alignment and limit at or
below bid. Trading permissions require View and Trade without Transfer.

## Live decisions

Only for a separately authorized pilot. The session wrapper has two
distinct live actions. Neither belongs in a test script.

1. The authorize-only action takes one operator label. It starts a
   fresh run, checks portfolio scope, rehearses and requires exact live
   confirmation. It saves decision.json and exits without submission.
2. The send-once action takes only the exact printed run name. It can
   place a real order. It checks the saved decision against the baseline,
   preview, original opening time and rehearsal. It requires a second
   exact SEND ONCE confirmation and another wallet read. The original
   deadline still applies. Never select a run by recency.

The exclusive approved.json handoff precedes live execution. The normal
submission engine retains the portfolio lease through outcome storage.
It validates before claiming, after claiming and after the durable send
marker. Each phase checks permissions, portfolio, admission, history,
balances, product, preview and book. The reporting callback prints the
original claim path and saves attempt.json before the marker.

## Recovery and reconciliation

Never repeat a send or ambiguous cancellation. Preserve the run, claim,
observed response and all sibling records. A failure may leave a saved
approval or blocking claim. A marker alone cannot prove transmission.
If the claim path was lost, use the original approved.json when present.

    cargo run --offline --locked -p pauli-submit --example pilot_locate -- "$APPROVAL_FILE"

Missing evidence is inconclusive. Follow [Post-trade](pilot-posttrade.md)
to inspect the exact attempt, resolve uncertainty, observe, capture fills,
audit, publish, record and verify. Cancellation requires separate review.
Monitor racing fills even after acknowledgment.

After verified execution completion, RUN is the full original wallet
directory, ATTEMPT is the canonical claim and OBSERVATION is the exact
directory printed by after.

    python3 scripts/coinbase_pilot_wallet.py after "$RUN" "$ATTEMPT"
    python3 scripts/coinbase_pilot_wallet.py verify "$OBSERVATION" "$ATTEMPT"

If after.json exists but wallet.json was never created, use audit in
place of verify. Both operate offline. Never overwrite reports.

Compare available plus held balances. BTC credit equals recovered lots
times historical increment. USD debit equals trade value plus USD fees.
Any residual, hold or cap breach requires review and returns 3. A match
returns 0. Other failures are inconclusive. Sequential observations
cannot exclude transfers, delays or unrelated activity. A match alone
cannot establish causation.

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

Nine fictional cases reject claim reuse. Claim, marker and decline
remain blocked. Six completions verify twice. Never copy fictional
state to live directories. Cargo offline mode only controls dependencies.

Use trusted stable storage. Checksums detect accidental changes. Locks
coordinate cooperating processes. The trading transport uses Ed25519,
restricted HTTPS endpoints, bounded responses, no redirects and no
automatic retries. History covers visible orders only. Production riskrt
authorization remains unverified.
