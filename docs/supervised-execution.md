# Supervised BTC-USD execution

See [Operations](operations.md), [Persistence](persistence.md) and
[Post-trade](pilot-posttrade.md). Real execution and authenticated
production riskrt authorization remain unverified.

## Practice

Use an interactive terminal in the original checkout with private ignored
.env_dev and the existing claims and locks. Leave live execution on hold
while the host clock is unstable. Start a new practice with either command.

    python3 scripts/coinbase_pilot_session.py practice-start
    python3 scripts/coinbase_pilot_session.py practice-start --offset-bps 15

The default offset is 5 basis points below the initial bid. The wrapper
accepts 5 to 50 whole basis points only on practice-start. The second
command is a separate experiment. A wider offset can still become
marketable. A pass at 15 does not validate 5.

The wrapper builds first and captures a fresh preview and wallet baseline.
The first process checks trading-key scope and rehearses with the View-only
key. Review the exact payload, portfolio, modeled cost, fees and expiry.
Enter the displayed PRACTICE ONE ORDER line. It saves practice-handoff.json
and prints the complete practice-finish command. Run that exact command
from the same checkout after checking the run name.

The second process reloads the offline review and creates practice-resume.json
exclusively before prompting. Review the payload again and enter the exact
PRACTICE SEND line. It rechecks both accounts and performs three View-only
rounds. Success writes practice.json under artifacts/coinbase-pilot-wallet/run-*
and prints SPLIT PRACTICE PASSED. Neither step authorizes, claims, submits
or cancels. Practice cannot be converted into a live session.

For both prompts in one process without the trading-key check, use

    python3 scripts/coinbase_pilot_session.py practice

Never automate input or rush a review. Late input fails when read.
On interruption, expiry or a dirty preview including
PREVIEW_INVALID_LIMIT_PRICE_POST_ONLY, preserve the run. Start fresh
for another practice. Never remove markers, reprice a reviewed order
or disable post-only.

## Session clock

Expiry is the earlier of draft creation plus 30 seconds and evidence
recording plus 60 seconds. Both prompts use that original UTC deadline.
Linux sessions also compare elapsed time from /proc/uptime and a local
Instant. The clock reserves 10 ms once for uptime truncation. The largest
elapsed estimate wins. A process change never renews the budget.

Split practice and live decisions require readable Linux procfs and the
same boot ID. Handoffs retain its hash, original and saved samples, elapsed
budget and expiry. Pre-upgrade records without a clock cannot resume.
Preserve any existing attempt and follow recovery before further action.

A sampled reversal, changed boot, expiry or divergence over 100 ms between
UTC and uptime or local elapsed time and uptime stops the session. This
limit never extends expiry. Sampling cannot detect all transient steps
or a shared error across clocks. It cannot repair host time.

In split practice, clock_version 2 uses milliseconds throughout.

- setup_ms includes draft, baseline verification and key check.
- handoff_ms measures uptime from checkpoint to restore including shell
  and startup. handoff_wall_ms is the corresponding UTC diagnostic.
- total_ms is budget consumed including both inputs and the gap.
  remaining_ms is sampled before saving the result. Together they equal
  deadline_ms minus start_ms. Nested timing brackets only the final
  validation probe and samples the same session countdown.

Initial preview and baseline capture, live persistence, transmission and
response are outside practice timing.

## Independent diagnostics

    bash scripts/coinbase_pilot_key_check.sh
    bash scripts/coinbase_pilot_rehearsal.sh BTC-USD 25.00 artifacts/coinbase-live/claims artifacts/coinbase-live/locks
    python3 scripts/coinbase_pilot_timing.py --measure-only
    python3 scripts/coinbase_pilot_timing.py --practice-only
    python3 scripts/coinbase_pilot_wallet.py baseline

Keep each run separate. Standalone timing measures three checks with zero
or one prompt. Keep older prepare, approval and submission examples separate
from the session procedure. They do not inherit the session handoff guard.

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
lease through outcome storage. The session checks time around validation
before claim, after claim and after the durable send marker. Each phase
checks permissions, portfolio, admission, history, balances, product,
preview and book. The callback reports the claim and saves attempt.json
before the marker. A final clock check precedes order transport. Expiry
after dispatch does not discard a response. A transport failure is uncertain.

## Recovery and reconciliation

Never repeat a send or ambiguous cancellation. Preserve the run, claim,
response and sibling records. A marker cannot prove transmission. A failure
may leave a blocking claim. If its path is lost, use the original approved.json.

    cargo run --offline --locked -p pauli-submit --example pilot_locate -- "$APPROVAL_FILE"

Missing evidence is inconclusive. Follow [Post-trade](pilot-posttrade.md)
to inspect the attempt, resolve uncertainty, monitor, capture fills, audit,
publish, record and verify. Review cancellation separately and monitor racing
fills even after acknowledgment.

After verified completion use the original wallet directory as RUN, canonical
claim as ATTEMPT and the directory printed by after as OBSERVATION.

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
