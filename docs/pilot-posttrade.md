# Coinbase pilot operator runbook

Use [Supervised execution](supervised-execution.md) for host checks, credentials,
rehearsal, practice and offline validation. See [Persistence](persistence.md)
for record formats. This procedure grants no trading authority.

## Before a live decision

Use the original Pauli checkout and existing ignored state. Keep the portfolio
quiet. Keep Coinbase Advanced Open Orders and order history accessible
independently of Pauli. Stay present until the order reaches a verified terminal state.
If a remainder is working, review cancellation immediately. A GTC order can
outlive the approval and closing a terminal does nothing to the order.

Run these checks from the active checkout.

    umask 077
    LOCKS=artifacts/coinbase-live/locks
    cargo fmt --all -- --check
    TMPDIR="$PWD/artifacts" cargo test --offline --locked -p pauli-submit --lib publication::tests

Use trusted local storage with room for evidence, hard links and directory
sync. The shared submission writer syncs a private file before linking it to
an unoccupied final name. A failed sync can leave a complete name visible.
Leave any .pauli-*.tmp files from interrupted writes alone. Never promote them,
remove claims, edit records, change state directories or reset locks.

Run the full offline validation in [Supervised execution](supervised-execution.md),
including the post-trade demo and nine-case restart drill. On WSL,
review current Windows time source, last sync and offset from PowerShell.

    Get-Service -Name W32Time
    w32tm.exe /query /status /verbose
    w32tm.exe /stripchart /computer:time.windows.com /dataonly /samples:15 /period:2

On every host, check clock continuity after restart or resume. The local 100 ms
divergence limit measures elapsed time. Check UTC offset separately.
Use one command at a time and stop on unexplained drift or any failure.

    python3 scripts/coinbase_pilot_clock.py --seconds 300
    bash scripts/coinbase_pilot_key_check.sh
    bash scripts/coinbase_pilot_rehearsal.sh BTC-USD 25.00 artifacts/coinbase-live/claims "$LOCKS"
    python3 scripts/coinbase_pilot_timing.py --measure-only
    python3 scripts/coinbase_pilot_session.py practice-start

Use only the freshly printed practice-finish command. Check matching portfolio
scopes, the View-only history scan, available cash, zero holds, admission
and review time remaining. Expect no claim, authorization, submission or
cancellation. Key verification checks permissions. The live path also scans
history using the trading key before claiming. Never bypass a veto.
The preview simulates risk approval. Production riskrt remains separate.

## Only for a separately authorized live session

Use the integrated session only. Set OPERATOR to your audit label.
With explicit authorization, the first command asks for local approval only.

    python3 scripts/coinbase_pilot_session.py authorize-only "$OPERATOR"

Check portfolio, client ID, BTC-USD spot BUY, exact quantity and price,
post-only GTC, estimated fees and the 25.00 USD modeled cap. The default
offset is 5 bps. Never carry a practice override into a live run.

Set RUN_NAME to the exact name from that decision. Only the next command
can submit the buy. It needs a second manual confirmation. Both prompts
share the earlier of draft plus 30 s and preview evidence plus 60 s.

    python3 scripts/coinbase_pilot_session.py send-once "$RUN_NAME"

Never repeat a send. On expiry, interruption or error, stop and inspect.
Never reprice, renew automatically or use a standalone submit example.

## Find the original attempt

Keep the original output. RUN is a directory, RUN_NAME is its basename.
Set it for the later wallet check.

    RUN="artifacts/coinbase-pilot-wallet/$RUN_NAME"

If the claim path is missing, locate it from the original approval.

    cargo run --offline --locked -p pauli-submit --example pilot_locate -- "$RUN/approved.json"

Set ATTEMPT to the exact original .attempt.json claim, never the wallet
attempt.json pointer. Inspect after the submitting process has stopped.

    python3 scripts/coinbase_pilot_posttrade.py inspect "$ATTEMPT"

- AcceptedRecorded or verified resolution with a matching target leads to observation.
- SendStartedOutcomeMissing or UncertainRecorded requires a marker and positive identity recovery.
- ClaimOnly, DeclineRecorded or NotSentThisRunRecorded requires review. Stop.
- Missing, unreadable or conflicting evidence requires manual investigation.
  Check Coinbase independently. A marker alone cannot prove transmission.
  Save printed replies and response-review.json if present. Neither grants authority.

## Recover an uncertain identity

Only for an eligible marked attempt without a saved resolution, use the
View-only history scan and targeted lookup under the original lease.

    cargo run --offline --locked -p pauli-submit --features live-trading --example resolve_order -- capture-live "$ATTEMPT" "$LOCKS" .env_dev

Verify a saved resolution offline, including after restart.

    cargo run --offline --locked -p pauli-submit --example resolve_order -- verify "$ATTEMPT" "$LOCKS"

Require a unique match to the original order. No match is inconclusive.
If unresolved, preserve everything, check the venue and escalate to support.
Do not guess an identity or submit a replacement.

## Monitor and separately authorize cancellation

Observe immediately after confirmed acceptance or verified recovery.
Each invocation makes one observation. Repeat manually while working or pending.

    python3 scripts/coinbase_pilot_posttrade.py observe "$ATTEMPT"

Check the exact target, state, cumulative size and pending flag. For Working
or PartiallyFilled with cancellation_eligible true, no prior cancel attempt
and a new explicit operator decision, this command can cancel the remainder.

    cargo run --offline --locked -p pauli-submit --features live-trading --example cancel_order -- --cancel-exact-saved-order .env_dev "$ATTEMPT" "$LOCKS" "$OPERATOR"

Review the fresh target and confirm manually. Observe again after every
result, including timeout or failure. Never repeat a cancellation. Fills
can race an acknowledgment. For CancelPending or Unresolved, observe and
investigate. A FAILED status requires review even if venue_terminal is true.

If Pauli is unavailable, independently check the original portfolio, order
identity, size, price and status in [Coinbase Advanced](https://help.coinbase.com/en/coinbase/trading-and-funding/advanced-trade/order-management).
Only with separate authorization, a uniquely identified open order and
no prior or uncertain cancellation, use its individual Cancel order action.
Never use Cancel all. Preserve timestamps and evidence. Escalate ambiguous
cases to Coinbase Support and continue monitoring.

## Reconcile and verify after restart

After FILLED, CANCELLED or EXPIRED, capture a fresh order and fills scan
after any cancellation records. Set EVIDENCE to the printed evidence_path.

    python3 scripts/coinbase_pilot_posttrade.py capture "$ATTEMPT"
    python3 scripts/coinbase_pilot_posttrade.py audit "$ATTEMPT" --evidence "$EVIDENCE"

Require stable settled observations, no pending cancel, matching lots,
status, fill count, value and fees, terminal_ready true and WithinCap.
Zero fills can qualify. For a discrepancy preserve actual executions and
investigate. After review publish once, then record completion once.

    cargo run --offline --locked -p pauli-submit --example complete_order -- publish "$ATTEMPT" "$EVIDENCE"
    cargo run --offline --locked -p pauli-submit --example complete_order -- record "$ATTEMPT" "$LOCKS"

If publication may have succeeded, verify the existing checkpoint first.

    cargo run --offline --locked -p pauli-submit --features live-trading --example reconcile_order -- verify "$ATTEMPT" "${ATTEMPT%.json}.terminal"

Never republish. Stop on an incomplete directory. If verified and completion
is absent, record once. If present, verify. Only then collect wallet balances.

    python3 scripts/coinbase_pilot_posttrade.py verify "$ATTEMPT"
    python3 scripts/coinbase_pilot_wallet.py after "$RUN" "$ATTEMPT"

Execution verification always reports `wallet_reconciled: false`. Check the
separate wallet report for `status: matched`, `within_cap: true`,
`holds_present: false` and zero unexplained movement in both currencies.

Set OBSERVATION to the exact printed directory. If after.json exists but
wallet.json is absent, run this offline recovery command once.

    python3 scripts/coinbase_pilot_wallet.py audit "$OBSERVATION" "$ATTEMPT"

In a fresh shell restore the original checkout and exact paths and run
both offline checks. Compare the reports with the first verification.

    python3 scripts/coinbase_pilot_posttrade.py verify "$ATTEMPT"
    python3 scripts/coinbase_pilot_wallet.py verify "$OBSERVATION" "$ATTEMPT"

Require completion_verified true, a matched wallet, zero holds and zero
unexplained movement. BTC credit equals filled lots times historical increment.
USD debit equals gross value plus USD fees. Compare available plus held.
For zero fills expect zero movement and fees. Exit 3 means review. Other
nonzero exits are inconclusive. Keep the diagnostic directories and manifests.
Execution verification leaves wallet_reconciled false by design. The separate
wallet result cannot rule out unrelated activity. Neither check authorizes
another order or establishes Ferrumdesk accounting or riskrt release.

To check a diagnostic manifest offline, set DIAGNOSTIC to that exact report
directory. Treat these hashes as checks for accidental changes.

    PYTHONPATH=scripts python3 -c 'import sys; from pilot_posttrade_manifest import verify; print(verify(sys.argv[1]))' "$DIAGNOSTIC"
