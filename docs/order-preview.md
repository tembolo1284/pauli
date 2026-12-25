# Order preview, cash budgets and risk handoff

## Purpose

Pauli prepares, previews and executes immutable order
intents subject to explicitly established limits.

The read-only preview path never creates orders or
reserves actual funds.

The initial pilot supports a single USD spot buy using
a base-sized, post-only GTC limit order.

Multi-leg execution and derivatives remain separate
future milestones.

## Cash-budget sizing

Supported pilot products:

- BTC-USD
- ETH-USD
- SOL-USD

The budget includes a modeled fee reserve and is capped
locally at USD 25.00.

All sizing uses checked fixed-point arithmetic.

The sizing algorithm:

1. Establish the product's base and price increments.
2. Select a passive limit price.
3. Calculate the largest affordable whole-lot quantity.
4. Round the limit notional upward to USD cents.
5. Apply the configured fee buffer.
6. Round the cash reservation upward to USD cents.
7. Verify that the modeled reservation fits the budget
   and available balance.

The current pilot fee buffer is 100 basis points.

Example using fictional BTC at USD 100,000:

| Parameter | Value |
|---|---:|
| Cash budget | 25.00 USD |
| Base increment | 0.00000001 BTC |
| Whole lots | 24,750 |
| Base quantity | 0.00024750 BTC |
| Limit notional | 24.75 USD |
| Modeled reservation | 25.00 USD |

Actual Coinbase commissions may differ from the
configured fee buffer.

The modeled reservation is not a guarantee of actual
fees, order acceptance or execution.

The preview is not a hard account-level spending cap.

## Credential policy

Two independently scoped Ed25519 credentials are used.

Read-only credentials:

- View enabled.
- Trade disabled.
- Transfer disabled.

Trading credentials:

- View enabled.
- Trade enabled.
- Transfer disabled.

Both credentials must target the same portfolio.

Credentials belong exclusively in local configuration.

The `.env_dev` file must not be tracked by Git.

Before creating replacement credentials:

```bash
git check-ignore -v .env_dev
git ls-files -- .env_dev
```

The second command must return no tracked files.

Previously exposed credentials must be revoked.

Offline integration, unit tests and synthetic
execution demonstrations require no credentials.

## Read-only preview

Example:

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

Cargo's offline flag controls dependency fetching.
The example itself uses authenticated read-only
Coinbase requests.

No order submission request is made.

The original explicit-lots syntax remains supported:

```text
ENV_FILE PRODUCT LOTS NEW_EVIDENCE_PATH
```

The separate local preflight example may optionally
request venue preview feedback following an
insufficient-balance rejection.

Venue feedback never overrides a local rejection.

## Preview acceptance

The supported preview request preserves:

- Portfolio.
- Product.
- Side.
- Quantity.
- Limit price.
- Post-only behavior.

The client order ID is validated and removed from the
venue preview request but retained in local evidence.

A passing local preview requires:

- Valid product metadata.
- Fresh market observations.
- Consistent portfolio identity.
- Appropriate credential permissions.
- Sufficient available balance.
- Valid product increments and minimum sizes.
- No explicit venue errors.
- No venue warnings.
- A nonempty venue preview ID.
- Budget-compatible estimated economics when budget
  mode is selected.

Unknown error and warning codes remain visible.

Missing or malformed fee estimates prevent budget
approval.

A successful preview does not authorize submission.

## Immutable preview evidence

Preview evidence binds:

- Execution proposal and leg.
- Portfolio identity.
- Client order ID.
- Historical instrument increments.
- Whole base lots and price ticks.
- Exact prepared destination payload.
- Intent fingerprint.
- Market observations.
- Selected venue preview response fields.

The evidence envelope includes a SHA-256 checksum.

The checksum detects modifications. It does not
authenticate the evidence author.

PreviewIntent reconstructs the original order and
checks the regenerated payload and intent fingerprint.

Historical reconstruction does not establish current
freshness, a passing venue preview or execution
authorization.

## Operator approval

The existing Pauli operator approval remains bound
to the exact immutable plan digest.

Plans have an explicit mode:

- OfflineOnly
- SupervisedLive

Approval is time-limited.

A local operator approval is not an authenticated
riskrt decision.

## Standalone riskrt integration

The standalone integration lives under:

```text
integrations/riskrt/
```

It requires a sibling riskrt repository containing:

- crates/riskrt-crypto
- integrations/pauli

It maintains an independent Cargo workspace and
lockfile.

Its pauli-submit dependency does not enable the
live-trading feature.

The existing synthetic reservation demonstration
can be run using:

```bash
RUN_DIR=$(mktemp -d)

cargo run --offline --locked \
    --manifest-path integrations/riskrt/Cargo.toml -- \
    "$RUN_DIR/riskrt-demo"
```

The demonstration creates fictional preview evidence,
reserves modeled cash, restarts, consumes the approval,
verifies the prepared payload and recovers again.

Never reuse a synthetic risk journal for live
execution.

## Reservation-to-execution handoff

The offline handoff coordinates:

- A portfolio execution lease.
- A durable riskrt reviewer.
- A verified immutable preview intent.
- An operator-approved Pauli plan.
- A matching reserved risk approval.
- Pauli's one-send execution permit.
- A simulated submission transport.

The coordinator verifies:

1. The plan is OfflineOnly.
2. The transport mode is Simulator.
3. The operator approval remains valid.
4. The complete approved preview matches the
   reconstructed preview record.
5. Portfolio identities match.
6. Risk approval identity and intent fingerprint match.
7. Proposal, leg and client order ID match.
8. The normalized risk order matches the intent.
9. The risk approval is still Reserved.
10. The operator plan expires no later than the
    risk approval.
11. The modeled cash reservation and preview fee
    estimates satisfy the pilot policy.
12. Pauli admission and the supplied final validator
    approve the attempt.

Only after these checks does the handoff:

1. Persist the Pauli one-send claim.
2. Durably consume the matching risk approval.
3. Compare the prepared payload with the claimed
   payload.
4. Enter Pauli's existing single-attempt execution
   orchestration.

The existing execution orchestration retains its
send-start marker, final checks and outcome storage.

An observed response is retained in the execution
receipt even if saving that response fails.

## Cross-journal failure handling

Pauli and riskrt have different durable records.

The handoff does not provide an atomic distributed
transaction across these records.

Instead, it uses conservative ordering and preserves
evidence after failure.

A claim that already exists must not be deleted to
permit another attempt.

A consumed reservation remains active until a
separately verified terminal reconciliation.

An interrupted or ambiguous attempt never authorizes
automatic resubmission.

## Recovery states

The read-only inspect_handoff operation joins risk
approval state with Pauli attempt state.

| Riskrt state | Pauli state | Interpretation |
|---|---|---|
| Reserved | No matching claim | Not yet handed off; not itself execution authority |
| Reserved | ClaimOnly | Interrupted before consumption; blocked |
| Consumed | ClaimOnly | Interrupted before send marker; blocked |
| Consumed | SendStartedOutcomeMissing | Transmission uncertain; blocked |
| Consumed | UncertainRecorded | Reconcile by client order ID; blocked |
| Consumed | AcceptedRecorded | Monitor and establish terminal status |

Unreadable or inconsistent records require review.

The recovery view is informational.

It does not grant permission to retry, create a new
claim, or release a reservation.

Pauli portfolio clearance alone is insufficient to
establish that riskrt has released its reservation.

Both execution and risk ownership must be considered.

## Terminal reconciliation

A successful submission is not a confirmed fill.

A cancellation acknowledgment is not confirmation
that an order has been cancelled.

Fills may race with cancellation.

A consumed risk approval must remain reserved until
verified terminal evidence and a sufficiently recent
reconciled portfolio snapshot support release.

The current handoff does not invoke riskrt terminal
reconciliation automatically.

The supervised execution guide remains authoritative
for monitoring, cancellation, reconciliation and
completion evidence.

## Workspace validation

From the Pauli repository root:

```bash
cargo fmt --all

cargo check --offline \
    --workspace \
    --all-targets \
    --locked

cargo test --offline \
    --workspace \
    --locked

cargo clippy --offline \
    --workspace \
    --all-targets \
    --locked \
    -- -D warnings
```

Live-feature compilation and testing:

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

These commands do not execute the live submission
example.

## Integration validation

Format and update the standalone integration lockfile:

```bash
cargo fmt \
    --manifest-path integrations/riskrt/Cargo.toml

cargo check --offline \
    --manifest-path integrations/riskrt/Cargo.toml \
    --all-targets
```

Run the handoff tests:

```bash
cargo test --offline --locked \
    --manifest-path integrations/riskrt/Cargo.toml \
    --test handoff \
    -- --nocapture
```

Run full integration validation:

```bash
cargo test --offline --locked \
    --manifest-path integrations/riskrt/Cargo.toml

cargo clippy --offline --locked \
    --manifest-path integrations/riskrt/Cargo.toml \
    --all-targets \
    -- -D warnings
```

The integration tests use deterministic fictional
market observations, risk snapshots and transport
responses.

The fixture validator does not authenticate live
market or account data.

The handoff currently verifies PlanDraft's serialized
evidence_record field. Changes to this schema must
remain compatible or be rejected.

## Remaining live-execution work

The production integration must establish:

- Authenticated current portfolio evidence.
- Complete and reconciled risk snapshot collection.
- Exclusive ownership across risk and execution.
- Durable risk reservation before submission.
- Risk-aware final checks.
- Exact risk approval consumption.
- Conservative recovery of cross-journal failures.
- Verified terminal release.

The existing live adapter is unchanged by this
offline integration.

Do not interpret synthetic handoff success as
authenticated live riskrt integration or
authorization to submit an order.

## Part 7B: configurable offline passive buy planning

The fixture-only planner allows a modeled USD cap from positive cents
through $1000 (subject to the $1 and venue notional minimums), a
0–50 basis point offset from the observed bid, and an explicit
tick-aligned USD price ceiling. For example:

```bash
cargo run --offline --locked -p pauli-intent \
    --example passive_policy -- --offline \
    --budget-usd 100.00 --offset-bps 12 --ceiling-usd 47000
```

The book is the compiled-in historical fictional fixture; it is not
current venue data. The observation clock is fixed for deterministic
replay. Zero joins the bid in this offline example only. Positive offsets
round away from the bid with the existing minimum of ten ticks. A
selected price above the ceiling is refused, not silently repriced.

Whole-lot sizing uses the existing cent-rounded notional and 100 bp
modeled fee-buffer arithmetic. The reported modeled reserve is not
a reservation or a fee guarantee. All authority flags are false;
the report has no client order identity, portfolio binding, approval,
or venue submission payload. The new OfflineBudget type is not
accepted by the supervised pilot, whose $25 maximum, default 5 bp
offset and existing positive offset range are unchanged.

Validate the fixture demo and refusals with:

```bash
bash scripts/passive_policy_demo.sh
```

Actual larger supervised budgets require an explicit riskrt-bound
policy, immutable approval binding and matching post-trade/recovery
evidence. Live IOC submission, sells, ETH and SOL are not enabled here.
