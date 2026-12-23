# Supervised BTC-USD execution

See [Operations](operations.md), [Persistence](persistence.md) and
[Post-trade](pilot-posttrade.md). Real execution and authenticated
production riskrt authorization remain unverified.

## Practice

Use an interactive terminal in the original checkout with private ignored
.env_dev and the existing claims and locks. Keep live execution on hold
while host time is unstable. Start one fresh practice.

    python3 scripts/coinbase_pilot_session.py practice-start

The default initial offset is 5 basis points below bid. For a separate
experiment, practice-start accepts 5 to 50 whole basis points.

    python3 scripts/coinbase_pilot_session.py practice-start --offset-bps 15

The wrapper builds first and captures a fresh preview and wallet baseline.
The first process checks trading-key scope and rehearses with the View-only
key. Review the payload, portfolio, modeled cost, fees and expiry.
Enter the displayed PRACTICE ONE ORDER line. It saves practice-handoff.json
and prints the complete practice-finish command. Check its run name and
run that exact command from the same checkout.

The second process reloads the offline review and exclusively creates
practice-resume.json. Review the payload again and enter the exact
PRACTICE SEND line. It checks both accounts and performs three View-only
rounds. Success writes practice.json under artifacts/coinbase-pilot-wallet/run-*
and prints SPLIT PRACTICE PASSED. Neither step authorizes, claims, submits
or cancels. Practice cannot become a live session.

For both prompts in one process without the trading-key check, use

    python3 scripts/coinbase_pilot_session.py practice

Never automate input or rush a review. Late input fails when read.
On interruption, expiry or a dirty preview including
PREVIEW_INVALID_LIMIT_PRICE_POST_ONLY, preserve the run. Start fresh
for another practice. Never remove markers, reprice a reviewed order
or disable post-only. A wider offset can still become marketable.

## Session clock

Expiry is the earlier of draft creation plus 30 seconds and evidence
recording plus 60 seconds. Both prompts use the original UTC deadline.
Linux sessions compare UTC elapsed time, /proc/uptime and a local Instant.
Reserve 10 ms once for uptime truncation. The largest elapsed estimate
wins. A process change never renews the budget.

Split practice and live decisions require readable Linux procfs and the
same boot ID. Handoffs retain its hash, original and saved samples, elapsed
budget and expiry. Records without a clock cannot resume.

A sampled reversal, changed boot, expiry or divergence over 100 ms between
UTC and uptime or local elapsed time and uptime stops the session.
Sampling cannot detect all transient steps or shared clock errors.
The divergence limit never extends expiry.

In split practice, clock_version 2 uses milliseconds throughout.

- setup_ms includes draft, baseline verification and key check.
- handoff_ms measures uptime from checkpoint to restore including shell
  and startup. handoff_wall_ms is the corresponding UTC diagnostic.
- total_ms includes both inputs and the gap. Its sum with remaining_ms
  equals deadline_ms minus start_ms. Nested timing brackets the final
  probe. Initial preview, wallet capture, live persistence, transmission
  and response are outside practice timing.

## Independent diagnostics

    bash scripts/coinbase_pilot_key_check.sh
    bash scripts/coinbase_pilot_rehearsal.sh BTC-USD 25.00 artifacts/coinbase-live/claims artifacts/coinbase-live/locks
    python3 scripts/coinbase_pilot_timing.py --measure-only
    python3 scripts/coinbase_pilot_timing.py --practice-only
    python3 scripts/coinbase_pilot_wallet.py baseline

Keep runs separate. Standalone timing measures three checks with zero
or one prompt. Older prepare, approval and submission examples do not
inherit the session handoff guard. Never pass session approvals to them.

## Policy and live decisions

One BTC-USD post-only GTC limit buy with a 25.00 USD modeled cap including
fees. Round notional up to cents and add a 1% reserve rounded up to cents.
Preview commission must stay within 1% of exact notional. Both available
USD and the cap must cover modeled cost and preview total. Fees are estimates.

The baseline must finish within 15 seconds before draft creation. Reject
holds, changed accounts or balance movement at wallet recheck. Venue limits
include 5 seconds of book age, 10 seconds of request duration, 2 seconds of
future skew, 100 basis points of spread and 15 seconds of snapshot age.
Check historical units, tick alignment and limit at or below bid. Require
View and Trade without Transfer and matching portfolio scope.

Only a separately authorized pilot may use these actions. Keep both out
of test scripts.

1. authorize-only takes an operator label, starts fresh, checks scope,
   rehearses and requires exact live confirmation. It saves decision.json
   with the clock checkpoint and exits without submission.
2. send-once takes the exact run name. Never select by recency. It can
   place a real order. It verifies the decision against the opening time,
   baseline, preview and rehearsal, restores the clock, requires a separate
   SEND ONCE confirmation and checks the wallet again.

Exclusive approved.json precedes execution. The engine holds the portfolio
lease through the outcome write attempt. Session time checks surround
validation before claim, after claim and after the durable send marker.
Each phase checks permissions, portfolio, admission, history, balances,
product, preview and book. The callback reports the claim and saves
attempt.json before the marker. A final clock check precedes transport.

## Clock failures and outcome evidence

The execution engine compares the post-marker UTC sample with the marker
time. If it went backwards, transport is skipped. The claim and marker
remain blocking. Never delete them or repeat the send.

After transport, expiry alone does not discard a response. If the final UTC
sample precedes the pre-send sample, the receipt retains the classification
and reports a storage error. No invalid outcome timestamp is written.

On outcome storage error, the session tries to save response-review.json
in the original wallet run. Preserve terminal output even if this write
fails. This diagnostic cannot establish acceptance, release admission or
authorize a retry. Inspect canonical state first. A failed sync may leave
a file present. Stop for manual review on unreadable or conflicting records.

## Recovery and reconciliation

Never repeat a send or ambiguous cancellation. Preserve the run, claim,
response and sibling records. A marker cannot prove transmission. If the
claim path is lost, use the original approved.json as APPROVAL_FILE.

    cargo run --offline --locked -p pauli-submit --example pilot_locate -- "$APPROVAL_FILE"

Set ATTEMPT to the exact original claim path returned by Pauli.

    python3 scripts/coinbase_pilot_posttrade.py inspect "$ATTEMPT"

For an uncertain or missing outcome with a durable marker, follow
[Post-trade](pilot-posttrade.md) for identity recovery by original client ID.
No match is inconclusive. Never infer rejection from absence.

After persisted acceptance or verified resolution, monitor the same order.

    python3 scripts/coinbase_pilot_posttrade.py observe "$ATTEMPT"

A GTC order may remain working. Review cancellation separately and monitor
racing fills even after acknowledgment. After terminal status, follow
[Post-trade](pilot-posttrade.md) to capture, audit, publish, record and verify.

Use the original wallet directory as RUN and the directory printed by
after as OBSERVATION only after verified execution completion.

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
