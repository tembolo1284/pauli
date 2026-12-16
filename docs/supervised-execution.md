# Supervised execution

## Modes

Default builds support planning, read-only observations and simulation.

The `live-trading` feature compiles the authenticated order adapters.
The `submit_approved` example can place a real order; `cancel_order`
can request a real cancellation. The `live_key_check` and
`monitor_order` examples perform reads only.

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

The conservative pilot gate blocks another attempt until the prior
attempt is reconciled. There is no automatic claim cleanup or
completion-unblocking mechanism yet.

## Monitoring a saved acceptance

Use the original, canonical `*.attempt.json` file in the durable
claim directory. Its send-start and accepted outcome siblings must
exist and agree with the approval, claim timestamps and order identity.
The historical approval is validated at claim/send-start time, not
against its current expiry. OfflineOnly claims cannot access Coinbase.

The monitor authenticates with the View-only key and requests one
historical order using the saved venue ID:

```bash
cargo run -p pauli-submit --features live-trading --example monitor_order -- \
  .env_dev "$ATTEMPT_FILE"
```

Set ATTEMPT_FILE to the exact accepted live claim path. This command
does not place or cancel any order.

The authenticated portfolio and returned portfolio, order ID, client
ID, product, side, spot type, base-size units and limit configuration
must match. Missing or inconsistent fields fail closed. An unfamiliar
status is unresolved. A partial fill is cumulative base size, not a
new fill. FILLED requires the full approved quantity. A reported
terminal status does not establish fee or execution reconciliation.

## Supervised cancellation

A separate, explicit operator confirmation is bound to the exact
accepted claim's venue order ID and original plan digest. It expires
after 60 seconds. Cancellation does not need a new trade approval:
it is intended only to remove outstanding quantity, not create orders.

The following is an operator procedure for an **actual cancellation**,
not a development or test command. LOCK_DIR must be the same durable
lock directory used at submission.

```bash
cargo run -p pauli-submit --features live-trading --example cancel_order -- \
  --cancel-exact-saved-order .env_dev "$ATTEMPT_FILE" "$LOCK_DIR" operator
```

The example requires an interactive terminal, shows a read-only
observation and asks for the exact confirmation. It does not assume
that the order is still working when the operator confirms.

Under the portfolio lease, cancellation reloads the accepted claim,
checks both keys' permissions and portfolio scopes, and performs a
fresh targeted order lookup using the trading key. Only OPEN orders
with unfilled quantity and no pending cancellation can proceed.
The elapsed time from lookup start to send must not exceed 15 seconds.

The executor creates and synchronizes a sibling
`*.attempt.cancel-intent.json` containing the exact target, request,
operator confirmation and pre-send observation. Only then may it
send one POST to Coinbase's batch-cancel endpoint, with exactly one
saved venue order ID. No redirects or retries are permitted.

Once intent evidence exists, subsequent requests are blocked even
if a process died before sending. An outcome file without its intent
also blocks a new request. A successful per-order response is an
acknowledgment, not terminal status. Explicit per-order declines
and uncertain outcomes also require observation. The classified
response is retained separately from the outcome persistence result.

Repeat the **read-only** monitor to establish whether the venue reports
FILLED, CANCELLED, EXPIRED or FAILED. An order may fill during cancellation;
a cancelled order can have a nonzero cumulative fill. Reconcile individual
executions and fees before accounting for the terminal order.

Do not remove the original claim, send marker, cancellation intent or
outcome to enable a repeat request. Do not copy accepted claims into a
new execution directory. Missing or malformed evidence requires manual
review, not another POST.

API references:
- [Get Order](https://docs.cdp.coinbase.com/api-reference/advanced-trade-api/rest-api/orders/get-order)
- [Cancel Orders](https://docs.cdp.coinbase.com/api-reference/advanced-trade-api/rest-api/orders/cancel-order)

## Scope of current validation

The fee check uses a fresh destination preview estimate. It is not a
guarantee that fees or balances cannot change before execution.

The portfolio lock coordinates cooperating Pauli processes only.

Operator confirmation is a local audit record, not cryptographic
authentication or a riskrt service decision.

## Verification

Run these offline commands before using a trading key:

```bash
cargo fmt --all
cargo check --workspace --all-targets --locked
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo check -p pauli-submit --all-targets --features live-trading --locked
cargo test -p pauli-submit --features live-trading --locked
cargo clippy -p pauli-submit --all-targets --features live-trading --locked -- -D warnings
```

These tests do not submit or cancel Coinbase orders. The fixtures are
fictional. The monitor is a single observation, not a background
poller, and does not write fills into the recovery journal.

Before a separate authorized pilot, run live_key_check, which performs
no order creation. Rotate any genuine credentials previously exposed.

A real supervised order requires a new passing preview, a fresh
operator-approved plan and the explicit submit_approved command.

Do not reuse offline fixtures or expired approval files.
