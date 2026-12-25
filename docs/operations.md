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

Follow the [integrated pilot session](pilot-posttrade.md) for the
BTC-USD post-only GTC buy. The modeled $25 cap includes the fee
reserve. Price selection starts 5 bps below the best bid.
Complete timing and split practice on the active host. Review a fresh
plan, then confirm authorization and submission separately on that
same host and boot. Never reuse a decision or retry a send.

## Changing the execution host

On 2026-12-24 the System76 replayed the settled BTC-USD fill from
ASUS WSL. The execution audit verified completion. The separate
wallet replay matched BTC and USD exactly. The current keys passed
the same-portfolio check. This verified historical recovery only.

Use one active execution host per portfolio. Other laptops can run
offline tests or open a remote terminal on the active host.
Copied lock files cannot coordinate separate machines.

1. Stop all submitters. Resolve unknown outcomes and working orders
   on the current host before a planned move. Preserve every claim.
2. Transfer a fresh, checksummed snapshot of the complete
   `coinbase-live`, `coinbase-pilot-wallet` and
   `coinbase-pilot-posttrade` trees under `artifacts/`.
   Provision credentials separately. Never commit either to Git.
3. On a returning host, preserve its previous state separately.
   Compare histories before switching. Stop on missing or conflicting
   claims. Never merge directories or select a snapshot by timestamp.
4. Verify the transfer, replay completion and wallet evidence for
   each completed pilot, and check current portfolio identity, exchange
   history, balances and holds. Repeat host checks and rehearsal.
   Leave the former host inactive until another verified handoff.

The Mac replayed both prior executions and wallets before its own run on
2026-12-25. That run made the Mac the source for the next handoff. Git
carries no live state. Freeze the writer, verify all three trees and replay
every completed order and wallet before a returning host takes over.

Linux and native macOS support supervised execution.
The planned Faraday deployment uses one private
EC2 executor, encrypted EBS for active state and versioned S3 backups.
Prove recovery on a replacement host with the prior writer disabled.
Keep the paper deployment separate from live credentials.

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
