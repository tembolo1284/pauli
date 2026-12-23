# Supervised BTC-USD execution

See [Operations](operations.md), [Persistence](persistence.md) and
[Post-trade](pilot-posttrade.md). Production order execution and authenticated
riskrt authorization remain unverified. No diagnostic authorizes trading.

## Read-only diagnostics

From the original checkout, inspect one historical wallet run by its exact
name. For example, to review the earlier post-only rejection, run

    python3 scripts/pilot_preview_diagnostic.py run-04udvcqe

The tool checks the saved record checksum and reports a limited summary.
Exit 0 means it could report the record, even for a rejected preview.
The combined decision covers local, market, budget and venue checks.
The record may lack enough information to distinguish all local causes.
A preview ID alone proves nothing about acceptance. On market_preview
failure the wallet wrapper reports available evidence and still stops.
Never reuse a failed preview or reprice a reviewed payload.

Check the host separately, especially after WSL suspend or resume.

    timedatectl timesync-status
    python3 scripts/coinbase_pilot_clock.py --seconds 120
    timedatectl timesync-status

Compare the two NTP offsets and packet counts. The local monitor compares
elapsed wall, monotonic and boot time. It reports maximum interval and
cumulative differences. The signed monotonic-minus-raw delta is diagnostic
only. Review long sampling gaps separately. Exit 3 flags a reversal or
difference over 100 ms. Exit 2 means invalid input or unavailable clocks.
Exit 0 only describes the sampled window. Local clocks can share errors,
and samples cannot establish absolute UTC accuracy. Keep live execution
on hold during unexplained clock steps or unstable synchronization.

Independent authenticated checks use the existing private ignored .env_dev,
claims and locks. Keep each run separate.

    bash scripts/coinbase_pilot_key_check.sh
    bash scripts/coinbase_pilot_rehearsal.sh BTC-USD 25.00 artifacts/coinbase-live/claims artifacts/coinbase-live/locks
    python3 scripts/coinbase_pilot_timing.py --measure-only
    python3 scripts/coinbase_pilot_timing.py --practice-only
    python3 scripts/coinbase_pilot_wallet.py baseline

## Practice

Use an interactive terminal. Start one fresh run.

    python3 scripts/coinbase_pilot_session.py practice-start

The initial offset defaults to 5 basis points below bid. Only practice-start
accepts a custom offset of 5 to 50 whole basis points. A separate experiment
can use the following command.

    python3 scripts/coinbase_pilot_session.py practice-start --offset-bps 15

Review the new preview, wallet baseline, portfolio, modeled cap, fees and
expiry. The first process checks trading-key permissions and performs a
View-only rehearsal. Enter the displayed PRACTICE ONE ORDER line. It saves
practice-handoff.json. Check the run name and execute the exact printed
practice-finish command from the same checkout.

The second process creates practice-resume.json exclusively. Review the
payload again and enter the displayed PRACTICE SEND line. It checks both
accounts and performs three View-only rounds. Success saves practice.json
under artifacts/coinbase-pilot-wallet/run-* and prints SPLIT PRACTICE PASSED.
Neither action authorizes, claims, submits or cancels an order.

For both prompts in one process without the trading-key check, use

    python3 scripts/coinbase_pilot_session.py practice

Never automate input or rush review. Late input fails when read. On expiry,
interruption or a dirty preview preserve the run. A new practice requires
fresh evidence. Never remove markers or disable post-only. A practice run
cannot become a live session.

## Deadline and policy

Expiry is the earlier of draft creation plus 30 seconds and evidence
recording plus 60 seconds. Both prompts share one original deadline.
Linux sessions compare UTC elapsed time, /proc/uptime and a local Instant.
Reserve 10 ms once for uptime truncation. The largest elapsed estimate wins.

Split practice and live decisions require Linux procfs and the same boot ID.
A handoff preserves its hash, original and saved samples, elapsed budget and
expiry. Missing clock evidence, sampled reversal, boot change, expiry or
divergence above 100 ms against uptime stops the session.

Clock version 2 reports milliseconds. setup_ms includes draft, baseline
verification and key check. handoff_ms measures boot-relative time across
processes. handoff_wall_ms is the UTC comparison. total_ms plus remaining_ms
equals deadline_ms minus start_ms. Nested timing covers the final probe.
Initial preview, wallet capture, live persistence and transport are outside
practice timing.

The session supports one BTC-USD post-only GTC limit buy with a 25.00 USD
modeled cap including fees. Round notional up to cents and add a 1% reserve
rounded up to cents. Preview commission must stay within 1% of exact
notional. Available USD and the cap must cover modeled cost and preview
total. Fees are estimates.

The baseline must finish within 15 seconds before draft creation. Reject
holds, changed accounts or balance movement at wallet recheck. Venue limits
include 5 seconds of book age, 10 seconds of request duration, 2 seconds of
future skew, 100 basis points of spread and 15 seconds of snapshot age.
Check historical units, tick alignment and limit at or below bid. Require
View and Trade without Transfer and matching portfolio scope.

## Separately authorized live operations

Before authorization agree on a monitoring and cancellation procedure.
A GTC order can remain working after the review window. An observation
period does not automatically cancel it. Keep live actions out of tests.

1. authorize-only takes an operator label, starts fresh, checks scope,
   rehearses and requires exact live confirmation. It saves decision.json
   with the clock checkpoint and exits without submission.
2. send-once takes the exact run name. Never select by recency. It can
   place a real order. It verifies the decision against the opening time,
   baseline, preview and rehearsal, restores the clock, requires a separate
   SEND ONCE confirmation and checks the wallet again.

Never pass session approvals to standalone submission examples. They do
not inherit the session handoff guard. Exclusive approved.json precedes
execution. The portfolio lease covers the outcome write attempt. Validate
permissions, portfolio, admission, history, balances, product, preview and
book before claim, after claim and after the durable send marker. The
callback reports the claim and saves attempt.json before the marker.
A final clock check precedes transport.

## Recovery and reconciliation

Never repeat a send or ambiguous cancellation. Preserve the run, claim,
response and sibling records. A marker alone cannot prove transmission.
A UTC reversal between marker and pre-send samples blocks transport and
leaves the claim and marker blocking.

After transport, expiry alone does not discard a response. A final UTC
sample earlier than the pre-send sample prevents an inconsistent outcome
write. The receipt retains the classification. On outcome storage error
the session tries to save response-review.json in the original wallet run.
Preserve terminal output even if this fails. Diagnostics cannot establish
acceptance or release admission. A failed sync may leave a file present.
Stop for manual review on unreadable or conflicting records.

If the claim path is lost use the original approved.json as APPROVAL_FILE.

    cargo run --offline --locked -p pauli-submit --example pilot_locate -- "$APPROVAL_FILE"

Set ATTEMPT to the exact original claim path returned by Pauli.

    python3 scripts/coinbase_pilot_posttrade.py inspect "$ATTEMPT"

For an uncertain or missing outcome with a durable marker, follow
[Post-trade](pilot-posttrade.md) for identity recovery by original client ID.
No match is inconclusive. After persisted acceptance or verified resolution,
monitor the original order.

    python3 scripts/coinbase_pilot_posttrade.py observe "$ATTEMPT"

Review cancellation separately. Monitor racing fills even after acknowledgment.
After terminal status follow [Post-trade](pilot-posttrade.md) to capture,
audit, publish, record and verify. After verified completion use the original
wallet directory as RUN and the directory printed by after as OBSERVATION.

    python3 scripts/coinbase_pilot_wallet.py after "$RUN" "$ATTEMPT"
    python3 scripts/coinbase_pilot_wallet.py verify "$OBSERVATION" "$ATTEMPT"

If after.json exists without wallet.json, use audit in place of verify.
Both operate offline. Never overwrite reports. Compare available plus held.
BTC credit equals recovered lots times historical increment. USD debit equals
trade value plus USD fees. A residual, hold or cap breach returns 3 for review.
A match returns 0. Other failures are inconclusive. Sequential observations
cannot exclude transfers, delays or unrelated activity or prove causation.

## Offline validation

Run with the sibling Planck dependency available.

    cargo fmt --all
    cargo check --offline --workspace --all-targets --locked
    cargo test --offline --workspace --locked
    cargo clippy --offline --workspace --all-targets --locked -- -D warnings
    cargo check --offline -p pauli-submit --features live-trading --all-targets --locked
    cargo test --offline -p pauli-submit --features live-trading --locked
    cargo clippy --offline -p pauli-submit --features live-trading --all-targets --locked -- -D warnings
    python3 -m unittest discover -s scripts/tests
    bash scripts/coinbase_pilot_posttrade_demo.sh
    python3 scripts/coinbase_pilot_drill.py --offline

Nine fictional cases reject claim reuse. Claim, marker and decline remain
blocked. Six completions verify twice. Never copy fictional state to live
directories. Cargo offline mode controls dependency access only.

Use trusted stable storage. Checksums detect accidental changes. Locks
coordinate cooperating processes. Trading uses Ed25519, restricted HTTPS
endpoints, bounded responses, no redirects and no automatic retries.
History covers visible orders only.
