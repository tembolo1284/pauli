# Supervised execution

## Modes

Default builds support planning, read-only observations and simulation.

The live-trading feature compiles the Coinbase trading adapter.

The submit_approved example can place a real order. The live_key_check
example performs reads only.

## Credentials

The same selected dotenv file contains separate credentials:

- COINBASE_API_KEY_NAME
- COINBASE_API_SECRET
- COINBASE_TRADING_API_KEY_NAME
- COINBASE_TRADING_API_SECRET

The first pair must remain View-only.

The second pair must have View and Trade, without Transfer.

Both keys must target the approved portfolio.

## Supervised plan

The plan must have SupervisedLive mode, explicit operator confirmation
and an unexpired digest-bound payload.

Offline fixtures cannot reach the live entry point.

The initial pilot supports post-only USD buys for BTC, ETH and SOL,
with limit-price notional between $1 and $25.

## Final checks

Before transmission, the adapter checks:

- Trading permissions and portfolio identity.
- Agreement with the separately authenticated read-only portfolio.
- No existing open destination orders.
- No other unresolved local portfolio attempt.
- Current product restrictions and increments.
- Fresh balances and market observations.
- A fresh clean venue preview.
- Commission estimate within the configured 1% reserve policy.
- Available USD covering that reserve.
- Approval expiry and exact payload identity.

The order is never automatically repriced.

A moved market, expired plan or increased fee estimate rejects execution.

## Ownership

All Pauli submitters must share the same durable portfolio-lock and
claim directories.

A portfolio lock is held through outcome persistence.

Other applications and manual account activity do not participate in
this lock. Use a controlled portfolio for the supervised pilot.

## Sending

A client-ID claim and send-start marker are synchronized before the
transport is invoked.

The trading HTTP client disables redirects and request retries.

A transport object attempts submission at most once.

The adapter sends the exact approved payload.

## Outcomes

The response and outcome-persistence result are retained separately.

A timeout or uncertain response requires reconciliation.

An accepted order may remain open. Acceptance is not execution.

Cancellation and automatic fill monitoring are not implemented in this
adapter yet. An accepted pilot order must be monitored at Coinbase or
through the existing read-only lookup tools.

The conservative pilot gate blocks another attempt until the prior
attempt is reconciled. There is no automatic claim cleanup or
completion-unblocking mechanism yet.

## Scope of current validation

The fee check uses a fresh destination preview estimate. It is not a
guarantee that fees or balances cannot change before execution.

The portfolio lock coordinates cooperating Pauli processes only.

Operator confirmation is a local audit record, not cryptographic
authentication or a riskrt service decision.

## Verification

Run default and live-feature tests before using a trading key.

Then run live_key_check, which performs no order creation.

A real supervised order requires a new passing preview, a fresh
operator-approved plan and the explicit submit_approved command.

Do not reuse offline fixtures or expired approval files.
