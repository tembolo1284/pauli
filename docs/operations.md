# Coinbase pilot operations

Run from the Pauli checkout that owns the live state. See
[Supervised execution](supervised-execution.md) for validation and
[Post-trade](pilot-posttrade.md) for capture, cash audit and recovery.

## Before authorization

Use separate Ed25519 keys in the ignored local .env_dev file (400 or 600).
The view key needs View only. The trading key needs View and Trade.
Neither may have Transfer. Both must identify the same portfolio.
Keep credentials, raw diagnostics and artifacts out of Git.

Use the original durable artifacts/coinbase-live/claims and
artifacts/coinbase-live/locks directories. Stop if either is missing,
redirected or untrusted. Never create a fresh pair to clear admission.
Keep other clients off this portfolio throughout the pilot.

After offline validation, run these read-only checks separately.

    bash scripts/coinbase_pilot_key_check.sh
    bash scripts/coinbase_pilot_rehearsal.sh BTC-USD 25.00 artifacts/coinbase-live/claims artifacts/coinbase-live/locks

Require matching permissions and portfolio, clear admission, no observed
open orders, a clean preview, sufficient available USD and a passing cap.
Confirm zero submissions, zero cancellations and no order claim.
Rehearsal does not reserve funds or authorize execution.

## Separate operator decisions

Only an operator intending to authorize the exact order should invoke
coinbase_pilot_prepare.sh with arguments --authorize-only, BTC-USD, 25.00
and an operator label, in that order. It obtains a new preview and runs
pilot_authorize interactively. Review the portfolio, client ID, post-only
GTC buy, price, base size, costs, digest and expiry before confirming.
Keep the printed approval path. Preparation stops without sending.

Only after a separate decision to submit, the live-trading example
pilot_submit takes --send-budgeted-approved-plan followed by .env_dev,
the exact approval file, the original claims directory and the original
locks directory. It can send a real order immediately without another
prompt. Do not chain it to preparation. The legacy operator_plan and
submit_approved examples are outside this budget-bound workflow.

## After invoking submission

Keep the exact original attempt path and all output. If output is lost,
use portfolio_status with the original claims directory, locks directory,
portfolio ID and live mode. Match the client ID and plan digest.
Never select the newest file. Never resend on failure or ambiguity.

- Accepted or verified resolution. Inspect and observe the exact attempt.
  Continue observation while working. Acceptance does not establish a fill.
- Declined. Preserve the code and stop for review.
- Uncertain or missing outcome with a valid send marker. Use resolve_order
  capture-live with the attempt, original locks and .env_dev, then verify
  with the attempt and locks. An absent match leaves the order unresolved.
- Claim only, damaged evidence or no-send with a marker. Stop for review.
  Do not delete files, release claims or force a resolution.
- Clean recorded no-send without marker or extra evidence. The client ID
  stays consumed. Any future order requires a new decision and fresh plan.

Cancellation requires its own decision and interactive cancel_order
confirmation for the saved open order. Retain the intent. Never repeat it.
Observe again after acknowledgment. Fills can race with cancellation.

## Completion

Follow the post-trade guide. Capture a settled terminal order and all fills
after any cancellation intent. Audit fees and total cash including partial
fills. Investigate discrepancies or AboveCap and preserve actual executions.
Publish once, record under the original lease, then verify in a fresh process.
Verified completion can clear admission. It never releases the client ID,
authorizes another order or establishes wallet reconciliation.
