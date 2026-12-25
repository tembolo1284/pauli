# Supervised BTC-USD execution

See [Operations](operations.md), [Persistence](persistence.md) and
[Post-trade](pilot-posttrade.md). Production execution and authenticated
riskrt authorization remain unverified. Never use a diagnostic, fixture or
practice run as approval. Keep credentials and artifacts out of Git.

## Host and read-only checks

From the original checkout, check clock stability after restarts or resume.

Linux compares wall, monotonic and boot time.

    python3 scripts/coinbase_pilot_clock.py --seconds 300

Native macOS compares wall, awake and continuous time. Keep the Mac
awake during review. After wake, check UTC and repeat the clock test.

    sntp -t 5 time.apple.com
    caffeinate -i python3 scripts/coinbase_pilot_clock.py --seconds 300

Exit 3 flags
a reversal or divergence over 100 ms. Exit 2 means invalid input or
unavailable clocks. Review sampling gaps and monotonic_minus_raw_ms on Linux
or awake_minus_monotonic_ms on macOS. Exit 0 covers the sampled interval
only. Check UTC accuracy separately. Keep live execution on hold during
unexplained clock steps or unstable synchronization.

With systemd-timesyncd active compare timedatectl timesync-status before
and after. On WSL using host time with timesyncd disabled, check the
Windows source, last successful sync and offset in PowerShell.

    w32tm.exe /query /status /verbose
    w32tm.exe /stripchart /computer:time.windows.com /dataonly /samples:15 /period:2

Use the existing private ignored .env_dev, claims and locks. Each command
below starts an independent check.

    bash scripts/coinbase_pilot_key_check.sh
    bash scripts/coinbase_pilot_rehearsal.sh BTC-USD 25.00 artifacts/coinbase-live/claims artifacts/coinbase-live/locks
    python3 scripts/coinbase_pilot_timing.py --measure-only
    python3 scripts/coinbase_pilot_timing.py --practice-only
    python3 scripts/coinbase_pilot_wallet.py baseline

For an old wallet preview use its exact run name. This example uses a previous
post-only rejection.

    python3 scripts/pilot_preview_diagnostic.py run-04udvcqe

The diagnostic checks the saved checksum. Exit 0 means the record was
readable, even for a rejected preview. A preview ID alone proves nothing
about acceptance. Combined checks may lack detail to isolate local causes.
On failure preserve the run. Never reuse a failed preview or reprice a plan.

## Practice

Use an interactive terminal. Choose one fresh start.

    python3 scripts/coinbase_pilot_session.py practice-start

The default offset is 5 basis points below bid. Only practice-start accepts
a custom offset of 5 to 50 whole basis points. Run this separately to test 15 basis points.

    python3 scripts/coinbase_pilot_session.py practice-start --offset-bps 15

Review the payload, baseline, portfolio, modeled cap, fees and deadline.
The first process checks trading permissions and runs a View-only rehearsal.
Enter the displayed PRACTICE ONE ORDER line. After practice-handoff.json
is saved, check the run name and use the printed practice-finish command
from the same checkout.

The second process exclusively creates practice-resume.json. Review the
payload again and enter PRACTICE SEND exactly as displayed. It checks both
wallet accounts and performs three View-only validation rounds. Success
saves practice.json in the original wallet run and prints SPLIT PRACTICE
PASSED. Neither step authorizes, claims, submits or cancels an order.

For single-process practice without the trading-key check, run

    python3 scripts/coinbase_pilot_session.py practice

Never automate or rush input. Expired input fails when read. Preserve
interrupted runs and start practice with fresh evidence. Keep post-only.

## Policy and history

The pilot session supports one BTC-USD post-only GTC limit buy. The
25.00 USD modeled cap includes estimated fees. Round notional up to cents
and add a 1% reserve rounded up to cents. Preview commission must fit 1%
of exact notional. Available USD and the cap must cover both the modeled
cost and preview total. Actual fees can differ.

The baseline must finish within 15 seconds before draft creation. Reject
holds, account changes or balance movement at wallet recheck. Require
View and Trade without Transfer and matching portfolio scope. Check
historical units, tick alignment and limit at or below bid. Limits include
5 seconds of book age, 10 seconds of book request duration, 2 seconds
of future skew, 100 basis points of spread and 15 seconds of snapshot age.

Coinbase can return an existing order for a reused client_order_id.
See [Create Order](https://docs.cdp.coinbase.com/api-reference/advanced-trade-api/rest-api/orders/create-order)
and [List Orders](https://docs.cdp.coinbase.com/api-reference/advanced-trade-api/rest-api/orders/list-orders).
Every new-order history scan checks the exact proposed ID on every
returned page, across visible products and statuses. Even a terminal
match blocks. Missing, non-string, blank, padded or control-containing
client IDs block inspection. Unknown or nonterminal status, duplicate
venue ID, incomplete pagination or extra authentication also block.

History visibility depends on venue scope and defaults. Scans cannot
prove global uniqueness or exclude concurrent activity. Keep durable
claims and the portfolio lease. On a collision preserve all evidence,
investigate the earlier order and stop. Never change the ID to get past
the check. Identity recovery uses a separate positive lookup.

## Deadlines and live operations

Expiry is the earlier of creation plus 30 seconds and evidence recording
plus 60 seconds. Both prompts share the deadline. Linux compares elapsed
UTC, /proc/uptime and a local Instant. macOS checks kern.bootsessionuuid,
UTC, continuous time, awake time and a local Instant. Keep both prompts
on the original host and boot. The largest elapsed estimate wins
with 10 ms reserved once on both platforms. Split handoffs require
the same boot ID, original and saved samples, elapsed budget and expiry.
Missing evidence, reversal, boot change, expiry or divergence above
100 ms between clocks stops the session.

Clock version 2 uses milliseconds. setup_ms covers draft, baseline check
and key check. handoff_ms measures boot-relative time across processes.
handoff_wall_ms gives the UTC comparison. total_ms plus remaining_ms equals
deadline_ms minus start_ms. Nested timing covers the final probe. Initial
preview, wallet capture, live persistence and transport fall outside it.

Agree on monitoring and cancellation before any live authorization.
A GTC order may remain working past expiry. No timer cancels it.

1. authorize-only takes an operator label, starts fresh, checks scope,
   rehearses and requires exact live confirmation. It saves decision.json
   with the clock checkpoint and exits without submission.
2. send-once takes the exact run name and can place a real order.
   It verifies the decision, opening time, baseline, preview and rehearsal,
   restores the clock, requires separate SEND ONCE confirmation and
   rechecks the wallet. Never select the newest run automatically.

Never pass a session approval to standalone examples. They lack the
session handoff guard. Exclusive approved.json precedes execution.
The lease covers the outcome write attempt. Permissions, portfolio,
admission, history, balances, product, preview and book are checked before
claim, after claim and after the durable send marker. The callback reports
the claim and saves attempt.json before the marker. A final clock check
precedes transport. Trading uses Ed25519, restricted HTTPS endpoints,
bounded responses, no redirects and no automatic retries.

## Recovery

Never repeat a send or ambiguous cancellation. Preserve the original run,
claim, response and siblings. Failed sync can leave files present. Stop on
unreadable or conflicting records. Checksums detect accidental changes.
Use trusted stable storage and the same locks for cooperating processes.

A marker alone cannot establish transmission. A history veto with a
durable no-send record still consumes the client ID. Without a marker or
extra evidence that record alone leaves other IDs locally admissible.
With a marker the portfolio stays blocked. Never remove either record.

UTC rollback between marker and pre-send samples blocks transport.
After transport, expiry alone does not discard a reply. A timestamp
earlier than the pre-send sample prevents an inconsistent outcome write.
The receipt retains classification. On storage failure the session tries
to save response-review.json. Preserve terminal output even if this
fails. Diagnostics cannot establish acceptance or release admission.

If the path is lost, set APPROVAL_FILE to the original approved.json.

    cargo run --offline --locked -p pauli-submit --example pilot_locate -- "$APPROVAL_FILE"

Set ATTEMPT to the exact original claim returned by Pauli.

    python3 scripts/coinbase_pilot_posttrade.py inspect "$ATTEMPT"

For an uncertain or missing outcome with a marker follow [Post-trade](pilot-posttrade.md)
for recovery by original client ID. No match is inconclusive. Only after
persisted acceptance or verified resolution monitor that exact order.

    python3 scripts/coinbase_pilot_posttrade.py observe "$ATTEMPT"

Review cancellation separately. Monitor racing fills after acknowledgement.
At terminal status follow Post-trade to capture, audit, publish, record and
verify. Set RUN to the original wallet directory and OBSERVATION to the
directory printed by after.

    python3 scripts/coinbase_pilot_wallet.py after "$RUN" "$ATTEMPT"
    python3 scripts/coinbase_pilot_wallet.py verify "$OBSERVATION" "$ATTEMPT"

If after.json exists without wallet.json use audit instead of verify.
Both run offline. Never overwrite reports. Compare available plus held.
BTC credit equals recovered lots times historical increment. USD debit
equals trade value plus USD fees. Residuals, holds or cap breaches return
3 for review. A match returns 0. Other failures are inconclusive.
Sequential observations cannot exclude unrelated activity or prove causation.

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

The history tests inject collisions before and after marker persistence.
The separate drill checks nine fictional cases, including six completions
verified twice. Keep fictional data out of live state. Cargo offline mode
controls dependency access only.
