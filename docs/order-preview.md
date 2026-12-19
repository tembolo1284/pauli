# Order preview and cash-budget sizing

Pauli's preview path evaluates a proposed order without
creating an order or reserving real funds.

The read-only client permits only the preview POST endpoint
and rejects credentials with Trade or Transfer permission.

The initial pilot is a single USD spot buy. It uses a
base-sized, post-only GTC limit order.

This is an execution demonstration, not a trading strategy.

## Cash budget

The budget option supports BTC-USD, ETH-USD and SOL-USD.

The amount includes a modeled fee reserve and is capped
locally at USD 25.00.

Whole base lots are computed using the live product
increments and a passive limit price.

The arithmetic is fixed-point, with no floating-point sizing:

1. Compute the largest whole quantity whose limit notional
   fits the conservative cap.
2. Round its notional upward to cents.
3. Apply the configured 100-basis-point buffer and round
   upward to cents.
4. Require that this modeled reservation fits both the
   budget and the available quote balance.

For fictional BTC at USD 100,000 and a base increment of
0.00000001 BTC:

| Parameter | Value |
|---|---:|
| Cash budget | 25.00 USD |
| Whole lots | 24,750 |
| Base quantity | 0.00024750 BTC |
| Limit notional | 24.75 USD |
| Modeled reservation | 25.00 USD |

This is not a guarantee of actual Coinbase fees or a fill.

The preview commission estimate must fit the buffer and
the preview order total must fit the budget.

Missing or malformed amounts prevent a passing result.

The live submission gate has not been changed to enforce
this cash-budget object.

The preview is not a hard account-level spending cap.

## Local validation

From the Pauli root:

```bash
cargo fmt --all

cargo check --offline \
    --workspace \
    --all-targets \
    --locked

cargo test --offline \
    -p pauli-intent \
    --locked \
    --test budget \
    --test preview_intent

cargo test --offline \
    --workspace \
    --locked

cargo clippy --offline \
    --workspace \
    --all-targets \
    --locked \
    -- -D warnings
```

Feature-specific validation:

```bash
cargo check --offline \
    -p pauli-submit \
    --all-targets \
    --features live-trading \
    --locked

cargo test --offline \
    -p pauli-submit \
    --features live-trading \
    --locked

cargo clippy --offline \
    -p pauli-submit \
    --all-targets \
    --features live-trading \
    --locked \
    -- -D warnings
```

None of these commands runs an order-submission example.

## Read-only venue preview

If any previously shared archive contained credentials,
rotate those keys before using them again.

Do not put credentials or unredacted live evidence in
archives shared outside the local environment.

When ready to make an authenticated read-only preview:

```bash
mkdir -p artifacts/previews

PREVIEW_FILE="artifacts/previews/pilot-$(date -u +%Y%m%dT%H%M%S%N).json"

cargo run --offline --locked \
    -p pauli-intent \
    --example market_preview -- \
    .env_dev \
    BTC-USD \
    --budget-usd 25.00 \
    "$PREVIEW_FILE"
```

Cargo's offline flag controls dependency fetching, not
the example's network requests.

This example fetches market and account evidence and
requests a Coinbase preview.

It never submits an order.

The existing explicit-lots syntax remains supported:

```text
ENV_FILE PRODUCT LOTS NEW_EVIDENCE_PATH
```

The separate local preflight example may optionally use
--venue-preview to retain venue feedback after an
insufficient-balance rejection.

A venue preview never overrides a local rejection.

## Preview request and response

The preview request retains:

- Product.
- Side.
- Portfolio.
- Base quantity.
- Limit price.
- Post-only behavior.

The original client order ID is validated and removed
from the venue preview request.

Unknown payload fields and unsupported configurations
are rejected.

A passing preview requires:

- A successful local preflight.
- Empty venue error and warning arrays.
- A nonempty preview ID.
- Successful modeled budget checks, when budget mode
  is selected.

Unknown venue errors and warnings remain visible.

Commission and order totals are destination estimates.
They do not replace durable risk reservation policy.

## Evidence

The saved preview binds:

- Original client order ID.
- Execution proposal and leg.
- Portfolio identity.
- Historical instrument increments.
- Quantity and price.
- Exact prepared order payload.
- Intent fingerprint.
- Market observation.
- Selected preview response fields.

A PreviewIntent can be reconstructed from verified
evidence.

Reconstruction verifies:

- Evidence envelope version.
- Record checksum.
- Historical instrument units.
- Regenerated Coinbase payload.
- Recalculated intent fingerprint.

Reconstruction alone does not establish a passing
preview, freshness or authorization.

Historical evidence may describe unsuccessful or expired
previews.

Do not treat a checksum as a signature.

Existing live freshness and approval gates remain
mandatory.

## Offline riskrt boundary

The standalone demonstration requires a sibling
riskrt checkout containing:

- riskrt-crypto
- riskrt-pauli

The integration is independent of Pauli's main
submission workspace.

```bash
cargo fmt \
    --manifest-path integrations/riskrt/Cargo.toml

cargo check --offline \
    --manifest-path integrations/riskrt/Cargo.toml \
    --all-targets
```

The first check creates the standalone lockfile if it
does not already exist.

Dependencies must be present in the local Cargo cache.

Run the demonstration:

```bash
RUN_DIR=$(mktemp -d)

cargo run --offline --locked \
    --manifest-path integrations/riskrt/Cargo.toml -- \
    "$RUN_DIR/riskrt-demo"
```

The program:

1. Creates fictional market and portfolio data.
2. Calculates a USD-budget-sized order.
3. Creates and verifies fictional preview evidence.
4. Reconstructs the exact execution intent.
5. Durably reserves modeled portfolio resources in riskrt.
6. Restarts and recovers the reservation.
7. Consumes the approval exactly once.
8. Verifies that the prepared payload matches the preview.
9. Restarts again.
10. Confirms the consumed reservation remains active.

Run lint validation:

```bash
cargo clippy --offline --locked \
    --manifest-path integrations/riskrt/Cargo.toml \
    --all-targets \
    -- -D warnings
```

No actual funds are reserved.

No credentials are read.

No order is transmitted.

Never reuse a synthetic risk journal for live execution.

## Operational boundary

The supervised execution guide remains authoritative for:

- Durable one-send claims.
- Expiring operator approval.
- Final live checks.
- Ambiguous submission recovery by client order ID.
- Order monitoring.
- Supervised cancellation.
- Terminal reconciliation.
- Admission of subsequent orders.

Never automatically resubmit an uncertain order.

Never delete a claim to enable another attempt.

Never interpret an accepted submission as a confirmed
fill.

Never interpret a cancellation acknowledgment as
confirmed cancellation.

## Next milestone

Bind an actual durable riskrt reservation to the live
submission gate.

Define failure, consumption and terminal release
semantics.

Validate the entire path offline before enabling a
supervised pilot.

Preview and local supervised authorization do not
establish authenticated live riskrt integration.
