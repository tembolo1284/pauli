# Pauli Operations

## 1. Purpose

This is the operator reference for running Pauli against
Coinbase Advanced Trade: credentials, read-only checks, and
the supervised single-order workflow from preview to durable
completion.

Read [Quick Start](quick_start.md) first. Everything there is
offline. Parts of this document are not.

## 2. Status

The live submission, cancellation, and terminal reconciliation
paths are implemented and tested against simulated transports
and fictional fixtures.

They have not yet been exercised through a complete real-order
lifecycle. Treat the first real order as a supervised pilot.

## 3. What Can Reach Coinbase

| Build | Example | Network effect |
|-------|---------|----------------|
| Default | Offline examples | None |
| Default | `public_product` | Public read |
| Default | `readonly_accounts`, `readonly_history` | Authenticated read |
| Default | `client_order_search --live`, `order_observation --live` | Authenticated read |
| Default | `live_preflight`, `market_preview` | Authenticated read and order preview |
| `live-trading` | `live_key_check`, `monitor_order` | Authenticated read |
| `live-trading` | `reconcile_order capture` | Authenticated read |
| `live-trading` | `submit_approved` | **Creates one real order** |
| `live-trading` | `cancel_order` | **Cancels one real order** |

`complete_order` and the `audit`, `publish`, and `verify`
subcommands of `reconcile_order` are offline in every build.

Order preview asks Coinbase to evaluate an order. It does not
create one and does not reserve funds.

### 3.1 Endpoints

| Method | Path | Used for |
|--------|------|----------|
| GET | `/api/v3/brokerage/market/products/{id}` | Product rules |
| GET | `/api/v3/brokerage/market/product_book` | Top of book |
| GET | `/api/v3/brokerage/key_permissions` | Permissions and portfolio |
| GET | `/api/v3/brokerage/accounts` | Balances |
| GET | `/api/v3/brokerage/orders/historical/batch` | Order history |
| GET | `/api/v3/brokerage/orders/historical/fills` | Fill history |
| GET | `/api/v3/brokerage/orders/historical/{id}` | One order |
| POST | `/api/v3/brokerage/orders/preview` | Order preview |
| POST | `/api/v3/brokerage/orders` | Submission, live only |
| POST | `/api/v3/brokerage/orders/batch_cancel` | Cancellation, live only |

Every request has a 5 second connect timeout and a 15 second
total timeout. Redirects are disabled. The trading session
also disables request retries.

## 4. Credentials

Credentials live in one dotenv file that you select explicitly
on the command line. The conventional name is `.env_dev`.

| Variable | Key | Required permissions |
|----------|-----|----------------------|
| `COINBASE_API_KEY_NAME` | Read-only | View only |
| `COINBASE_API_SECRET` | Read-only | |
| `COINBASE_TRADING_API_KEY_NAME` | Trading | View and Trade |
| `COINBASE_TRADING_API_SECRET` | Trading | |

Rules:

- Use two separate keys. The read-only key must not have Trade.
- Neither key may have Transfer permission.
- Both keys must target the same portfolio.
- Secrets must be Ed25519 keys in standard base64, either a
  32-byte seed or a 64-byte key pair. ECDSA keys are not
  supported.
- A variable that appears twice in the file is rejected.

The trading pair is needed only for the `live-trading`
examples. The read-only pair is enough for everything else.

The repository's `.gitignore` excludes `.env`, `.env.*`,
`.env_dev`, and `_env`. Do not commit credentials, place them
in source archives, or paste them into diagnostics.

Rotate any key that has been exposed.

## 5. Directories

Live operation needs two durable directories that already
exist and never move.

| Directory | Holds |
|-----------|-------|
| `CLAIM_DIR` | Attempt, outcome, cancellation, and completion records |
| `LOCK_DIR` | Portfolio lock files |

Every Pauli process that touches the same portfolio must use
the same pair. A second lock directory defeats the lock.

Do not use a temporary directory for a real order. The
repository ignores `/data/`, `/artifacts/`, and `/secrets/`,
which are reasonable homes.

File layouts are specified in [Persistence](persistence.md).

## 6. Read-Only Checks

Confirm connectivity without any key:

```bash
cargo run -p pauli-coinbase --example public_product -- BTC-USD
```

Confirm the read-only key:

```bash
cargo run -p pauli-coinbase --example readonly_accounts -- .env_dev
cargo run -p pauli-coinbase --example readonly_history -- .env_dev BTC-USD
```

Confirm both keys and that their portfolios agree:

```bash
cargo run -p pauli-submit --features live-trading \
    --example live_key_check -- .env_dev
```

`live_key_check` creates no order. Run it before any pilot.

The history report covers what these endpoints expose to the
key, bounded to 100 pages and 10,000 records per endpoint. It
is not a complete lifetime history, and the order and fill
scans are not an atomic snapshot.

## 7. Supervised Order Workflow

```mermaid
flowchart TD
    A["market_preview"] -->|"Evidence File"| B["operator_plan --approve"]
    B -->|"Approval File"| C["submit_approved"]
    C -->|"Attempt File"| D["monitor_order"]
    D --> E{"Terminal?"}
    E -->|"No, and it must stop"| F["cancel_order"]
    F --> D
    E -->|"Yes"| G["reconcile_order capture"]
    G -->|"Venue Evidence"| H["complete_order publish"]
    H --> I["complete_order record"]
    I --> J["complete_order verify"]
```

### 7.1 Pilot Limits

| Limit | Value |
|-------|-------|
| Products | BTC-USD, ETH-USD, SOL-USD |
| Order type | Post-only GTC limit buy, base-sized |
| Limit-price notional | 1 to 25 USD |
| Evidence age at approval | Under 60 seconds |
| Plan lifetime | At most 30 seconds |
| Commission estimate | At most 1% of notional |
| Open venue orders | None permitted |
| Other unresolved local attempts | None permitted |

### 7.2 Timing

The clocks are deliberately short.

`operator_plan` must start within 60 seconds of the moment
`market_preview` recorded its evidence. The plan it builds
expires 30 seconds after it is created, or 60 seconds after
the evidence, whichever comes first.

Typing the confirmation and running `submit_approved` both
have to fit inside that window. Prepare all three commands
before running the first one.

An expired plan is not a problem to work around. Collect new
evidence and start again.

## 8. Step 1: Preview

```bash
cargo run -p pauli-intent --example market_preview -- \
    .env_dev BTC-USD "$LOTS" "$EVIDENCE_FILE"
```

`LOTS` is the quantity in instrument lots. `EVIDENCE_FILE`
must not exist.

The example collects product rules, permissions, balances, and
the top of book, selects a passive buy price ten ticks below
the bid, runs local preflight, and requests a Coinbase preview.

If local preflight rejects on balance, or the venue preview is
not clean, the evidence is still saved and the example exits
with an error. Such evidence cannot be approved.

The price rule is a demonstration policy, not a strategy. The
risk approval at this stage is simulated.

## 9. Step 2: Approve

```bash
cargo run -p pauli-submit --example operator_plan -- \
    --approve "$EVIDENCE_FILE" "$APPROVAL_FILE" "$OPERATOR"
```

The example prints the product, client order ID, exact
payload, and expiry, then asks for this confirmation:

```text
APPROVE ONE ORDER <plan digest>
```

Read the payload before typing. The digest binds the payload,
the evidence, the historical instrument units, and the expiry.

`OPERATOR` is an audit label using the identifier character
set. It is a local record, not authentication.

Nothing is transmitted in this step.

## 10. Step 3: Submit

**This command can place a real order.**

```bash
cargo run -p pauli-submit --features live-trading \
    --example submit_approved -- \
    --send-exact-approved-plan \
    .env_dev "$APPROVAL_FILE" "$CLAIM_DIR" "$LOCK_DIR"
```

Under the portfolio lease, the adapter verifies:

- Trading key permissions and portfolio identity.
- Agreement with the separately authenticated read-only key.
- No open orders at the venue.
- No other unresolved attempt in `CLAIM_DIR`.
- Current product restrictions and the exact historical
  increments.
- Fresh balances and a fresh, passive market observation.
- A fresh clean venue preview.
- Commission estimate within the 1% reserve, and available
  USD covering it.
- Approval expiry and exact payload identity.

It then claims the client order ID, writes the send-start
marker, and sends the exact approved payload once.

The order is never repriced. A market move that makes the
price non-passive rejects execution.

### 10.1 Reading the Result

| Printed disposition | What happened | Do this |
|---------------------|---------------|---------|
| `Attempted(Accepted(..))` | Coinbase returned an order ID | Monitor it. Accepted is not filled. |
| `Attempted(Declined(..))` | Coinbase refused the request | Review the code. Do not resend. |
| `Attempted(Uncertain(..))` | Timeout or unusable reply | Reconcile by client order ID. Do not resend. |
| `NotSentThisRun { reason }` | A check failed after the claim. Nothing was sent. | Read the reason. See below. |

A check that fails before the claim ends the example with an
error and writes nothing. Collect new evidence and start again.

A `NotSentThisRun` outcome is recorded against the claim. If
no send-start marker was written, it is a clean no-send and a
new attempt is allowed. If a marker exists, the attempt needs
review and the portfolio stays blocked.

If the example reports that outcome persistence failed, keep
the printed response. The venue result still stands.

The example prints the saved outcome path, which ends in
`.attempt.outcome.json`. The matching `.attempt.json` file in
`CLAIM_DIR` is the `ATTEMPT_FILE` that every later step needs.

### 10.2 Uncertain Submission

Search the venue for the client order ID:

```bash
cargo run -p pauli-coinbase --example client_order_search -- \
    --live .env_dev "$CLIENT_ORDER_ID" BTC-USD BUY
```

No match in returned history is not proof of rejection. The
submission remains unresolved until evidence says otherwise.

The complete uncertain-submission recovery workflow is not yet
implemented. Resolve these by hand and keep every file.

## 11. Monitor

```bash
cargo run -p pauli-submit --features live-trading \
    --example monitor_order -- .env_dev "$ATTEMPT_FILE"
```

This reads one order using the View-only key. It places and
cancels nothing.

| State | Venue meaning |
|-------|---------------|
| `Working` | `OPEN`, nothing filled |
| `PartiallyFilled` | `OPEN`, cumulative fill below the order size |
| `CancelPending` | `CANCEL_QUEUED`, or a pending cancellation |
| `Filled` | `FILLED` with the full approved quantity |
| `Cancelled`, `Expired`, `Failed` | Terminal |
| `Unresolved` | Any other status |

The reported fill is cumulative base size, not a new fill.

A terminal status does not establish execution or fee
reconciliation. That is section 13.

There is no background poller. Run the command when you need
an observation.

## 12. Cancel

**This command can cancel a real order.**

```bash
cargo run -p pauli-submit --features live-trading \
    --example cancel_order -- \
    --cancel-exact-saved-order \
    .env_dev "$ATTEMPT_FILE" "$LOCK_DIR" "$OPERATOR"
```

It requires an interactive terminal. It shows a fresh
observation and asks for this confirmation:

```text
CANCEL ONE ORDER <venue order ID> <plan digest>
```

Constraints:

- Only an open order with unfilled quantity and no pending
  cancellation can proceed.
- The authorization expires after 60 seconds.
- No more than 15 seconds may pass between the pre-send lookup
  and the request.
- `LOCK_DIR` must be the directory used at submission.
- One cancellation request per accepted claim, ever.

The cancellation intent is saved before the request. Once it
exists, a second request is blocked, even if the first process
died before sending.

An acknowledgment is not a cancelled order. Run the monitor
again to learn the actual status. An order can fill during
cancellation, and a cancelled order can have a nonzero fill.

## 13. Reconcile

### 13.1 Capture

```bash
cargo run -p pauli-submit --features live-trading \
    --example reconcile_order -- \
    capture .env_dev "$ATTEMPT_FILE" "$VENUE_EVIDENCE_FILE"
```

Capture reads the order, pages through its fills, and reads
the order again. The raw responses are saved to a new,
checksummed file.

Missing final pages, repeated cursors, fills for another
order, and conflicting duplicate entries fail closed.

### 13.2 Publish, Record, Verify

These three are offline. They use the historical units bound
into the approved plan, so no increments are supplied by hand.

```bash
cargo run -p pauli-submit --example complete_order -- \
    publish "$ATTEMPT_FILE" "$VENUE_EVIDENCE_FILE"

cargo run -p pauli-submit --example complete_order -- \
    record "$ATTEMPT_FILE" "$LOCK_DIR"

cargo run -p pauli-submit --example complete_order -- \
    verify "$ATTEMPT_FILE"
```

`publish` audits the evidence and writes the terminal
checkpoint beside the claim. It requires a stable, settled
`FILLED`, `CANCELLED`, or `EXPIRED` order with every check
consistent. `FAILED` requires manual review.

`record` takes the portfolio lease, verifies the checkpoint
again, and writes the completion record.

`verify` reconstructs everything and compares it with what was
saved. It can be repeated at any time.

When a cancellation intent exists, the terminal evidence must
have been captured strictly after it. Capture again if needed,
into a new file.

### 13.3 Explicit-Unit Interface

`reconcile_order` also offers `audit`, `publish`, and `verify`
subcommands that take `BASE_INCREMENT` and `PRICE_INCREMENT`
as arguments.

Use them to inspect evidence before publishing, or for a
legacy claim that lacks bound units.

```bash
cargo run -p pauli-submit --features live-trading \
    --example reconcile_order -- \
    audit "$ATTEMPT_FILE" "$VENUE_EVIDENCE_FILE" \
    "$BASE_INCREMENT" "$PRICE_INCREMENT"
```

Supply the increments exactly as approved. Never guess them,
and never treat current venue metadata as proof of historical
metadata.

Completion through `complete_order` requires bound units.

## 14. After Completion

A completion record means the execution was reconciled against
venue evidence with the supported checks.

It does not:

- Release the client order ID claim.
- Authorize another order.
- Post positions or cash to ferrumdesk.
- Establish wallet or accounting reconciliation.

The admission gate remains conservative. Another attempt for
the same portfolio is refused while an earlier one exists in
`CLAIM_DIR` in any state other than a clean no-send.
Completion does not yet change that.

## 15. Rules That Have No Exceptions

- Never resend after a timeout or an uncertain reply.
- Never delete, move, copy, or edit a claim or its siblings.
- Never reuse an incomplete or corrupted checkpoint directory.
- Never reuse offline fixtures or expired approval files for a
  real order.
- Never run two Pauli processes against one portfolio with
  different lock directories.
- Never trade the pilot portfolio by hand while Pauli owns an
  order in it.

A failed record or verification calls for investigation, not
another request to the venue.

## 16. Coinbase References

- [Get Order](https://docs.cdp.coinbase.com/api-reference/advanced-trade-api/rest-api/orders/get-order)
- [List Fills](https://docs.cdp.coinbase.com/api-reference/advanced-trade-api/rest-api/orders/list-fills)
- [Cancel Orders](https://docs.cdp.coinbase.com/api-reference/advanced-trade-api/rest-api/orders/cancel-order)

## 17. Related Documentation

- [Quick Start](quick_start.md)
- [Architecture](architecture.md)
- [Persistence](persistence.md)
- [Testing](testing.md)
- [Roadmap](roadmap.md)
