# Pauli Roadmap

Canonical cross-project priorities: `faraday/docs/integration_design.md`.

## 1. Mission

Pauli is the durable execution gateway for the trading
ecosystem.

It owns:

- Execution authorization enforcement.
- Venue connectivity.
- Order submission.
- Order lifecycle management.
- Cancellation.
- Execution reconciliation.
- Restart and crash recovery.
- Verified execution evidence.

Pauli does not originate strategies, calculate fair value,
or independently establish portfolio risk limits.

## 2. Ecosystem Responsibilities

| Project | Responsibility |
|---------|----------------|
| Dirac | Research, strategies and trade proposals |
| ferrumquant | Valuation, carry, basis and hedge calculations |
| cuPricer | GPU-accelerated quantitative pricing |
| riskrt | Risk limits, exposure and authorization |
| Pauli | Durable execution and reconciliation |
| Planck | Matching engine and controlled execution venue |
| Maxwell | Market-data ingestion and reconstruction |
| ferrumdesk | Positions, accounting and reporting |
| ferrumlog | Structured operational and audit logging |
| Faraday | Infrastructure and integration testing |

Each project owns its authoritative state.

Cross-project communication should use explicit,
versioned contracts.

## 3. Implemented Foundations

### Execution Core

- Fixed-point quantities and prices.
- Venue-neutral order representation.
- Order lifecycle transitions.
- Execution deduplication.
- Durable journals.
- Checkpoint integrity validation.
- Deterministic recovery.
- Cumulative execution reconciliation.

### Coinbase Adapter

- Ed25519 authentication.
- Public product discovery.
- Public market observations.
- Authenticated account observations.
- Historical order and fill retrieval.
- Targeted venue-order lookup.
- Client-order-ID recovery.
- Local preflight.
- Venue preview.
- Feature-gated live submission.
- Targeted cancellation and monitoring.

### Supervised Execution

- Exact-payload operator approval.
- Approval expiry.
- Budget-bound approvals.
- Cooperative portfolio ownership.
- Durable one-send claims.
- Final account and product checks.
- Accepted, declined and uncertain outcome classification.
- Preservation of observed outcomes when persistence fails.
- Historical monitoring independent of approval expiry.
- Terminal settlement evidence.
- Recovery-aware portfolio admission.

Local operator approval remains distinct from an
authenticated external riskrt authorization.

### Planck Paper Execution

- Binary order-entry protocol integration.
- Durable client identities.
- Session login and resume.
- Monotonic client-order identifiers.
- Durable submission and cancellation claims.
- Report persistence and sequencing.
- Order registry.
- Reconstructed execution state.
- Same-epoch retained report recovery.

The demonstrated paper execution scenario established:

- Two submitted orders.
- Four matched lots.
- Six explicitly cancelled maker lots.
- No remaining open quantity.
- Identical execution and recovery receipts.
- Zero submission or cancellation requests during recovery.

Client interruption and abrupt process-failure laboratories
exercise recovery of missing reports.

The abrupt-failure scenario requires independent market-data
evidence before externally terminating the client process.

Planck-specific disconnect cancellation guarantees must not
be assumed to apply to Coinbase.

## 4. Coinbase supervised pilots

| Date | Host | BTC-USD result |
| --- | --- | --- |
| 2026-12-23 | ASUS WSL | One settled fill, replayed again on System76 |
| 2026-12-24 | System76 Pop!_OS | One settled fill and fresh-process replay |
| 2026-12-25 | Native macOS arm64 | One order, 10 fills, completion and wallet replayed in a fresh shell |

Each independently authorized post-only GTC buy stayed within its
$25 modeled cap including fees. All three terminal checkpoints and completion
records verified. Separate wallet replays matched BTC and USD exactly
with no remaining holds. No pilot exercised a live cancellation.

### 4.1 Scope

The supervised session starts 5 bps below the bid. Each new order
requires fresh evidence and separate operator decisions. Never reprice,
replace or retry automatically. Keep one active
execution host per portfolio. Verify the latest handoff before switching hosts.
Follow [Operations](operations.md) and [Post-trade](pilot-posttrade.md)
for the current procedure. The following component notes are historical.

### 4.2 Read-Only Preparation

    chmod 600 .env_dev

    bash scripts/coinbase_pilot_readonly.sh BTC-USD

Verify product observations, account availability,
credential scope and local credential protection.

A successful read-only observation is neither an
authorization nor a reservation of funds.

### 4.3 Read-Only Execution Rehearsal

    bash scripts/coinbase_pilot_rehearsal.sh \
        BTC-USD 25.00 "$CLAIM_DIR" "$LOCK_DIR"

The supplied claim and lock directories must be the
canonical persistent directories intended for
live execution.

The rehearsal performs:

- Fresh budget-based preview.
- Exact cash-requirement calculation.
- Portfolio lease acquisition.
- Durable admission inspection.
- Scope and View-only permission verification.
- Open-order checks.
- Fresh preview of the unchanged payload.
- Final snapshot validation.
- Rehearsal report publication.

The review is always OfflineOnly.

No live approval, submission claim, cancellation
claim or submission request is created.

The portfolio lease may create a local lock file.

### 4.4 Trading Key Verification

After satisfactory read-only preparation, establish
separate trading credentials.

The required policy is:

- View permission.
- Trade permission.
- No Transfer permission.
- Same intended portfolio as the View-only key.

Run:

    bash scripts/coinbase_pilot_key_check.sh

This invokes the existing read-only trading-key
verification example.

It does not create orders or approve execution.

### 4.5 Budget-Bound Authorization

The budgeted approval contains:

- Exact validated plan.
- Operator audit label.
- Approval timestamp.
- Exact confirmation.
- Integer-cent cash budget.

The confirmation binds both the existing plan digest
and the selected cash budget.

The original plan digest itself remains a digest of
the plan. The cash cap is bound through the separate
approval confirmation and retained approval record.

These mechanisms provide local audit consistency,
not cryptographic operator authentication.

Historical approvals without a cash budget retain
their original serialization and validation behavior.

The dedicated budgeted pilot submission entry point
rejects historical approvals lacking the cash cap.

### 4.6 Cash-Requirement Policy

The modeled reservation is calculated as:

1. Exact quantity multiplied by exact limit price.
2. Notional rounded upward to whole USD cents.
3. Modeled 1% fee allowance rounded upward to cents.
4. Sum of rounded notional and rounded allowance.

The modeled reservation must not exceed the
explicitly approved cash budget.

Each retained or fresh preview must also provide:

- Valid preview identity.
- No explicit errors.
- No explicit warnings.
- Parseable, positive order total.
- Parseable commission estimate.
- Commission within the modeled allowance.
- Preview total within the approved cash budget.

Available USD must cover both the modeled reservation
and the venue preview total.

The modeled cash cap is not a guarantee of actual
future venue fees or realized total debits.

### 4.7 Pilot Preparation

The dedicated preparation launcher accepts:

    bash scripts/coinbase_pilot_prepare.sh \
        --authorize-only PRODUCT BUDGET_USD OPERATOR_LABEL

It builds the required examples before obtaining
time-sensitive evidence.

It then requests a new preview and displays:

- Exact product and order payload.
- Portfolio.
- Client-order identity.
- Modeled cash requirement.
- Approval expiration.
- Exact operator confirmation.

The operator must explicitly type the confirmation.

No programmatic confirmation is permitted by the
pilot authorization example.

Preparation creates an approval but never invokes
order creation.

### 4.8 Explicit Live Submission

The pilot_submit example is the dedicated strict
budget-bound live entry point.

It requires:

- The explicit submission command.
- A current SupervisedLive approval.
- A bound cash budget.
- Verified credentials.
- The canonical claim and lock directories.

The actual execution path remains the existing
supervised live adapter.

The following validation checks occur:

1. Before creating the submission claim.
2. After acquiring the durable claim.
3. After synchronizing the send-start marker.

Budget and preview checks occur during every one
of these phases for budget-bound approvals.

A budget violation must prevent transport invocation.

No existing claim may be deleted to permit
another submission.

An expired approval requires fresh preparation,
not an extension of the stored timestamps.

Preserve the original claim and resolve any ambiguity before further execution.

### 4.9 Post-Submission Processing

An accepted order is not a completed execution.

After acceptance:

- Preserve the venue order identity.
- Preserve the original durable claim.
- Monitor order state.
- Reconcile cumulative fills.
- Preserve partial-fill evidence.
- Verify terminal settlement.
- Record durable execution completion.

If submission is uncertain:

- Keep the existing submission claim.
- Reconcile by client-order identity.
- Do not automatically retransmit.
- Block incompatible new execution.

If cancellation is separately authorized:

- Target the saved venue order identity.
- Persist cancellation intent first.
- Classify the response conservatively.
- Continue monitoring until terminal status.
- Include fills racing with cancellation.

## 5. Execution Invariants

1. Persist claims before transport.
2. Never remove claims to enable another attempt.
3. Treat ambiguous transport outcomes as uncertain.
4. Never equate acceptance with execution.
5. Never equate cancellation acknowledgement with cancellation.
6. Independently reconcile cumulative execution.
7. Verify client, order, product and portfolio identities.
8. Preserve approved budget and exact-payload evidence.
9. Preserve observed outcomes after storage failure.
10. Recover durable state before admitting new execution.
11. Never reuse a claimed client-order identity.
12. Never infer rejection from venue silence.
13. Require explicit authorization for additional live actions.
14. Never promote a rehearsal into live authorization.

## 6. Credential and Artifact Protection

- Keep credentials outside Git.
- Reject tracked credential files.
- Require restricted credential file permissions.
- Keep execution artifacts ignored by Git.
- Never expose credential values in diagnostic output.
- Never reuse exposed credentials.
- Preserve original attempt artifacts.

Git ignore rules do not remove earlier commits.

Portfolio locks coordinate cooperating processes,
not external applications or manual account activity.

Do not create alternative empty claim directories
to bypass existing execution evidence.

## 7. Validation

Standard workspace:

    cargo fmt --all

    cargo check --offline --workspace --all-targets --locked

    cargo test --offline --workspace --locked

    cargo clippy --offline --workspace \
        --all-targets --locked -- -D warnings

Budgeted pilot tests:

    cargo test --offline \
        -p pauli-submit \
        --features live-trading \
        --test pilot_cash_cap \
        --test pilot_budget_gate \
        --test pilot_budget_claim \
        --locked

Python laboratories:

    python3 -m unittest discover -s scripts/tests -v

Building the live-trading feature does not itself
authorize or execute an order.

Routine validation must never invoke pilot_submit
with real submission arguments.

## 8. Development Priorities

### Priority 1: Part 5B housekeeping and Revision 0.5

Part 5A is complete, including the authenticated View-only IOC preview on System76. Further Coinbase execution development remains parked until after Gate 3.

The BTC-USD IOC diagnostic uses the lower of the operator ceiling
and ask plus 2 bps rounded down to ticks. The $25 model includes a
100 bp fee buffer. It never creates an order, approval or reservation.

    cargo test --offline --locked -p pauli-intent --example ioc_preview
    cargo run --offline --locked -p pauli-intent --example ioc_preview -- --offline

Faraday maintains the canonical integration design. Its gate sequence
takes precedence over the backlog below.

- Gate 1 is active. Dirac and riskrt verify unchanged v2 DAY files
  for sequences 2 and 7 and reject bad inputs before reservation.
- Part 6 starts at Gate 2. Run the Faraday paper workflow with real
  registry bindings and history-scoped evidence. Client restart and
  redelivery must reproduce receipts without duplicate sends or postings.
  Release or expire the funded sequence 7 reservation without sending.
- Gate 3 proves venue continuity. Block unverified epoch changes.
  Resume Coinbase export replay, the IOC risk contract and ETH after Gate 3.
- Gate 4 covers AWS, feed recovery, logging and S3 restore.
- Gate 5 covers remote Ferrumdesk and supervised integration.

### Future pilot controls

- Allow an operator-selected USD budget including fees. Carry integer cents
  through preview, both confirmations, approval, cash audit and wallet replay.
  Keep prior $25 records replayable without relying on current defaults.
- Allow bounded offsets in basis points from the live bid or offer. Display
  both quotes, reference side, offset, rounded limit, quantity and cash cost.
  Enforce tick and lot rules, price guards and post-only checks. Reject stale
  quotes and crossing limits. Changes require a fresh preview and approval.
- Test rounding, fees, changed quotes and multi-fill replay offline. Live buys
  still use a $25 modeled cap and start 5 bps below bid. Offsets of 5 to 50
  whole bps are currently available only in split practice.

### Priority 2: Production Execution Lifecycle

- Unified operational CLI.
- Continuous execution supervisor.
- Bounded command and observation queues.
- Explicit backpressure.
- Periodic unresolved-order reconciliation.
- Startup and shutdown orchestration.
- Operational health reporting.

### Priority 3: Authenticated Risk Integration

- Versioned Dirac proposal contracts.
- Versioned riskrt approval contracts.
- Authentication of external approvals.
- Durable single-use approval consumption.
- Cash and inventory reservations.
- Reservation reconciliation.
- Exposure and position reconciliation.

Existing offline integration does not establish
production authorization.

### Priority 4: Market Data and Accounting

- Validated Maxwell observations.
- Market-data sequence and freshness enforcement.
- Durable execution publication to ferrumdesk.
- Cash, position and fee reconciliation.
- Structured ferrumlog events.
- Faraday deployment and integration testing.

### Priority 5: Multi-Leg Execution

- Strategy and individual leg identities.
- Exact quantity and notional tracking per leg.
- Independent venue order identities.
- Temporary unhedged exposure.
- Partial-fill handling.
- Hedge-completion instructions.
- Riskrt limits and reservations.
- Explicit recovery and unwind policies.

Multi-leg execution must not be presented as atomic
without an actual venue atomicity guarantee.

### Priority 6: Crypto Derivatives

- Dated futures.
- Perpetual futures.
- Funding observations.
- Margin and collateral controls.
- Derivative position reconciliation.
- Basis and carry execution.

Valuation belongs to ferrumquant and cuPricer.

Risk limits belong to riskrt.

Strategy selection belongs to Dirac.

Execution belongs to Pauli.

### Configurable supervised execution — Part 7B

- Fixture-only passive BTC-USD buy planning with explicit budget,
  bid-relative offset and hard price ceiling.
- Shared exact cent/lot sizing and positive-offset mathematics.
- Distinct planning-only budget type that cannot widen the pilot cap.
- Separate standalone offline riskrt integration binds the selected policy
  to a SHA-256 proposal identity and the existing immutable Pauli intent.
- Exact risk reservation, newer market validation without repricing,
  one durable consumption and read-only stable restart receipt.
- Next: parameterized supervised preview/risk authorization contract and
  durable post-trade/recovery evidence for that contract.
- Retain the existing live pilot limits until independently authorized.
- Marketable IOC submission and sell-side inventory controls remain
  subsequent milestones.

#### Part 7B batch 3 — parameterized preview diagnostic

- The separate `passive_preview` example uses a BTC-USD post-only GTC
  View-only request with no client order ID and no simulated risk approval.
- Explicit budget ($0.01–$1000, subject to minima), 0–50 bp bid-relative
  offset, hard ceiling and independently supplied expected portfolio.
- Modeled cash, product rules and scope checked before and after preview.
  Final market evidence never reprices the immutable request.
- Conservative response contract: exact returned base size, clean preview
  ID, nonnegative commission at or below 100 bp of limit notional, and exact
  reported total equal to limit notional plus commission. Venue estimates
  that do not meet this contract refuse; a real response must be validated
  before treating the diagnostic as accepted.
- Separate content-addressed diagnostic with both observed markets and
  account contexts, timestamps, preview response and original request.
  Offline replay recomputes checks and detects changed derived fields.
  Digest is not an authenticated signature, and the output is not legacy
  submission evidence or a risk approval.
- Offline fixture: `cargo run --offline --locked -p pauli-intent --example
  passive_preview -- --offline 100 12 47000 /tmp/new-preview.json`.
  Replay: same example with `--verify /tmp/new-preview.json`.
- Optional authenticated observation: same example with
  `--view-only EXPECTED_PORTFOLIO BUDGET OFFSET_BPS CEILING NEW_PATH`, using
  the existing .env_dev View-only key. Keep evidence private. No authenticated
  example is invoked by offline validation. No live pilot limits changed.
- Next: independently reviewed authenticated risk authorization contract,
  marketable IOC and inventory reservation controls.

#### Part 7B batch 2 — offline policy binding

The isolated `integrations/riskrt` workspace accepts the original typed
passive snapshot, explicit budget, offset and hard ceiling, scope/leg/order/
approval IDs, observation clock and deadline. A versioned SHA-256 binding
covers these controls, original quote and product rules. Its full 64-hex
digest becomes the riskrt proposal ID and is included in the existing
Pauli intent fingerprint. It is a content identity, **not a signature**.

Before risk reservation, the planner and riskrt must independently agree on
rounded limit notional, the 100 bp modeled fee reserve and total cash.
Riskrt additionally enforces its own portfolio, cash, price, exposure,
quantity, freshness, duplicate identity and kill-switch checks. The
reservation uses the existing standalone spot durable reviewer; it does
not use or modify the separate paper multi-leg package ledger.

Before consumption, require a newer market observation requested in a
strictly later second than the reservation. Recompute solely to verify
the original limit, quantity and reserve; any change requires a new
proposal. Product changes also refuse. The original risk policy and
snapshot must still be current and exactly match the durable reservation;
the adapter cannot substitute refreshed risk evidence in place. The
synthetic timestamps are not live feed authentication.

The prepared object is discarded rather than handed to any transport.
Recovery inspection reconstructs the proposal using its original inputs
and checks the persistent risk record. The receipt's outer risk state
reports actual synthetic reservation/consumption; its nested plan retains
the original planner's false authorization flags. A consumed hold remains
active; there is no release, posting, retry or execution completion claim.
An already consumed approval cannot be consumed again.

Run on an offline development machine with the sibling riskrt repository:

```bash
bash scripts/passive_risk_binding_demo.sh
cargo test --offline --locked --manifest-path integrations/riskrt/Cargo.toml
```

To explore a different synthetic budget/offset/ceiling, use a new directory
under a temporary root, and retain the same three controls for all actions:

```bash
sandbox="$(mktemp -d)"
for action in reserve consume inspect; do
    cargo run --offline --locked --manifest-path integrations/riskrt/Cargo.toml \
        --example passive_risk_binding -- "$action" "$sandbox/lab" 100 12 47000
done
```

This example uses a fixed fictional portfolio, account and market data.
Never point it at live state. The supervised live budget remains $25;
marketable IOC execution, sell authorization, and live cancellation
remain outside this batch.

### Part 7B Batch 4 — Preview-bound synthetic risk admission

The standalone riskrt integration now accepts an integrity-checked Batch 3
diagnostic only for the fixed fictional portfolio and Fixture provenance.
An independent caller supplies the exact expected digest, budget, offset,
ceiling and portfolio. A content digest does not establish authenticated
provenance or human identity. Live diagnostic files are refused here.

The full diagnostic digest determines the logical proposal, order and
approval identities; the existing immutable policy binding then commits
to the order economics and deadline. The original Batch 2 identities are
unchanged. Every reservation is independently assessed by riskrt; the
available balance in its snapshot cannot exceed the checked observation.
The deadline is no later than five seconds after diagnostic completion or
the original diagnostic window, rounded down to whole seconds. The risk
journal may shorten it further.

Both admission and consumption refuse changes to the reviewed price,
quantity, reserve, product rules or scope. Consumption also requires newly
observed market and portfolio evidence after reservation, and uses the
same independently supplied risk policy and snapshot as the durable approval.
After recovery the same diagnostic reconstructs the same stable receipt.
Duplicate consumption is refused with the hold retained. Separate files
or journals are not distributed deduplication; one authoritative journal
and portfolio owner remain mandatory.

The final fresh observations are checked in-process, not independently
attested or added to the risk journal. The journal binds the original
diagnostic digest through the existing proposal fingerprint; retain that
diagnostic and the operator-reviewed digest. No live order or network
path is added. Authenticated provenance, operator identity, durable
final-observation evidence and production authorization remain open.
The existing supervised $25 limit is unchanged.

Run `bash scripts/preview_authorization_demo.sh` on the offline development
machine with the sibling riskrt source. The $25, $100 and $1000 cases are
fictional, not live budgets. The demo checks byte-identical recovery
receipts, changed-budget refusals, and duplicate-consumption refusals.

### Part 7C Batch 1 — Configurable marketable-limit IOC policy

Offline BTC-USD buy planning now shares exact tick selection and product
guards with the legacy $25 IOC planner. It uses the separate OfflineBudget
type ($1000 planning maximum, not an approved risk budget). Slippage is
explicitly set in whole basis points (0 through 50, with 2 the reference
default). There is no automatic use of the default in the CLI.

For a buy, select the minimum of the operator's tick-aligned hard ceiling
and floor(ask_ticks * (10000 + slippage_bps) / 10000). A ceiling below
the observed ask refuses the plan. A tighter valid ceiling constrains the
original selection and is reported explicitly. Zero slippage selects the
observed ask. The limit is marketable only relative to that observation;
IOC may fill partially or not at all. This is not a market order.

Size the greatest whole-lot quantity at the selected worst-case limit.
Round notional up to cents, then reserve a modeled 100 bp fee buffer
rounded up to cents. Venue minimums apply to the planned order. The
fee model does not guarantee actual venue charges, and neither depth nor
settlement is established by these calculations. A plan does not create
any cash hold. Larger planning budgets cannot become PilotBudget.

The report has no order ID, portfolio, approval, transport, live conversion
or authenticated evidence. Fresh book checks apply at planning only.
Future batches must bind this original observation and controls to
riskrt approval and verify the immutable plan against fresh observations
before any supervised execution. No live IOC admission is added here.

Use the fictional fixture example:

```bash
cargo run --offline --locked -p pauli-intent --example ioc_policy -- \
    --offline --budget-usd 100 --slippage-bps 12 --ceiling-usd 47000
bash scripts/ioc_policy_demo.sh
```

### Part 7C Batch 2 — Durable fixture IOC risk binding

A dedicated riskrt durable adapter now accepts a BTC-USD buy limit IOC
only under the reserved fictional portfolio
`33333333-3333-3333-3333-333333333333`. Existing post-only GTC
normalization and preparation still reject IOC. No IOC preparation,
payload, risk approval token or live transmission path is added.

The Pauli binding retains the original typed snapshot, selected plan,
logical proposal and leg, market policy, deadline and deterministic order
and approval IDs. The IDs are stable for the same logical proposal and leg
even if price controls change; the intent fingerprint changes when the
bound controls or snapshot change. Rebuild the same inputs to inspect
the journal after restart. One exclusive synthetic journal and portfolio
lease are required; separate journals are not distributed deduplication.

Riskrt independently assesses the normalized limit order and reserves
USD. Pauli checks the rounded notional and full modeled fee reserve
against the plan before mutating the journal. Consumption requires an
unexpired approval, unchanged risk policy and risk snapshot, and a
strictly newer market observation. A changed bid or ask refuses
consumption even when a ceiling would preserve the selected limit.
Displayed depth may change; no fill is inferred.

Riskrt commits consumption exactly once and keeps the hold active.
The final fresh market observation is checked in-process, not written
into the risk journal. The returned receipt is not authenticated
evidence of submission, settlement or terminal outcome. No actual
orders, postings or releases occur. Production IOC authorization,
fee evidence, authenticated provenance and terminal reconciliation
remain separate later milestones.

Run `bash scripts/ioc_risk_binding_demo.sh` with the sibling
riskrt repository containing the fixture IOC adapter. The demo uses
fresh temporary journal roots; each action is a separate process.
It verifies byte-identical recovery receipts and unchanged journal
bytes for changed-control and duplicate-consumption refusals.

### Part 7C Batch 3 — Configurable View-only IOC preview diagnostic

A separate `ioc_preview_diagnostic` example consumes the configurable
offline IOC policy, without constructing an order intent, client order
ID or submission payload. The new typed `IocPreviewRequest` reaches
only the previously restricted preview endpoint; the legacy $25 IOC
preview and supervised GTC interfaces are unchanged.

- Explicit budget (OfflineBudget, maximum $1000), slippage (0–50 bps),
  and tick-aligned hard ceiling. These are diagnostic controls, not
  executable budget authority.
- One scoped active USD account, View-only key, unrestricted BTC-USD
  product and adequate cash for the modeled worst-limit reserve.
- An internally reconciled full-size preview estimate: exact base size,
  positive estimated average price at or below the selected limit,
  exact size × price + fee = total, no warnings/errors, fee at most
  the modeled 100 bps of worst-limit notional. Rounded, missing or
  ambiguous estimates refuse. This conservative contract is not a
  guarantee of full fills or realized fees.
- Independently recollect product, scope, USD availability and quote
  after preview. Require unchanged bid and ask, limit, quantity,
  and reserve with newer quote timestamps. Depth may change.
  No silent repricing, automatic retry, approval or reservation.
- Per-call and overall time guards. The wall/monotonic interval is
  checked in the live diagnostic process; replay checks retained wall
  timestamps. Collection is sequential and cannot prove atomicity.
- Strict create-new private JSON diagnostic, synchronized file and
  directory, content digest and full semantic replay. A partial or
  conflicting file refuses. The retained fields are typed observations,
  not the raw venue response or a signature; self-consistent fabricated
  inputs are not authenticated by replay.

Offline acceptance on any development host:

    bash scripts/ioc_preview_diagnostic_demo.sh

Individual fixture and separate-process replay (use a fresh path):

    cargo run --offline --locked -p pauli-intent --example ioc_preview_diagnostic -- --offline 50 2 47000 /tmp/new-ioc-preview.json
    cargo run --offline --locked -p pauli-intent --example ioc_preview_diagnostic -- --verify /tmp/new-ioc-preview.json

An optional authenticated View-only diagnostic requires
`--view-only EXPECTED_PORTFOLIO BUDGET SLIPPAGE_BPS CEILING NEW_PATH`,
the View-only `.env_dev`, current operator-supplied ceiling, and a
private output directory. It refuses changed market observations.
Only run it deliberately; the offline checker never opens credentials
or contacts the venue. No live IOC submission capability or authority
is added. Retained diagnostic evidence is not a risk approval.

### Part 7C Batch 4 — Durable fixture IOC execution and recovery

The standalone riskrt integration now consumes the existing fixture IOC
approval and journals one synthetic attempt. It creates a new execution
directory, persists the claim and registration, consumes risk authority,
and synchronizes the Pauli send marker before publishing the simulated
report. This is not an authenticated preview-bound approval and cannot
construct a live submission transport.

- Fixed fictional depth gives full, partial or zero fills at or below
  the immutable limit. Remainders receive simulated destination
  cancellation. The fictional fee is 50 bps of each exact fill value;
  gross plus commission must fit the modeled reservation and cash cap.
- The terminal report must agree with replayed core lifecycle quantity,
  count and status. Reopening requires the consumed risk record, exact
  claim, retained deterministic report and exact journal prefix.
- Recovery can append only missing reconciliation events from the
  retained report. A send marker without a report is inconclusive;
  a second attempt refuses even after restart. Existing completion
  records must match the entire reconstructed journal.
- The demo interrupts after the send marker and after the report with
  a journal prefix, then uses fresh processes to recover or refuse.
  It verifies identical completion receipts and unchanged journal
  bytes on repeated recovery and duplicate attempts.
- All holds remain retained. Modeled debit and cancellation are not
  postings, release authority, real fills or proof of venue continuity.
  Separate fixture roots do not provide distributed deduplication.
  Corrupt or partial evidence is not repaired automatically.

Run `bash scripts/ioc_simulation_demo.sh` with the sibling riskrt
fixture adapter. The offline checker invokes it without credentials.

### Part 7C Batch 5 — Preview-bound fixture IOC admission

The fictional IOC preview is independently reloaded and replayed against
an expected digest and exact controls. Only the distinct IOC fixture
portfolio is supported; asserted View-only venue captures are refused.
The diagnostic digest derives stable risk and order identities in a
separate domain from ordinary fixture proposals. The preview and risk
plans must match exactly. A different diagnostic cannot reuse this approval.

- Admission expires no later than five seconds after diagnostic completion
  or the original diagnostic window, whichever is earlier. Riskrt may
  impose an earlier expiry. Reserve checks product, scope, quote and cash;
  risk evidence cannot predate diagnostic completion at second resolution.
- Require independently later market and product/permission/balance
  observations after risk issuance. Refuse price, product, scope,
  risk-version or insufficient cash changes; never reprice. A trial
  consumption against a clone of the registry rejects altered risk inputs
  even at the same version before any execution claim. Riskrt rechecks
  on durable consumption.
- The claim and simulated report retain the reviewed digest, controls,
  admission market, context, time, risk cash/version observations and
  a digest of the full risk consumption inputs using riskrt's event codec.
  Recovery requires the same retained evidence and consumption time,
  not current conditions or another risk decision. A claim with no report
  cannot complete. Existing unbound simulation evidence remains compatible.
- This is a caller-supplied fixture, not an authentication or consensus
  boundary. Preserve the authoritative fixture journal and attempt root;
  separate journals do not deduplicate across hosts. The deterministic
  example reconstructs its fictional inputs on restart. Authenticated
  observation persistence and distributed ownership remain production work.
  All holds remain retained; no postings or releases.

Run `bash scripts/ioc_preview_admission_demo.sh` for full, partial, zero
and unresolved synthetic attempts and separate-process replay. No new
live IOC capability, cancellation authority or credential access is added.

### Part 7D Batch 1 — Offline BTC-USD spot sell planning

A sell is an explicit base quantity, not a reuse of the buy cash budget.
The caller supplies a fictional complete-and-idle settled/available inventory
observation with matching currency and product, within the market age limit.
Available inventory may not exceed settled inventory; dust rounds down only
for available lots. Requested size must already be aligned to whole lots.
Oversells, stale observations, and unmet venue minimums are refused.

- Passive: join the ask or add a ceiling-rounded offset of 1–50 bps
  (at least 10 ticks for a positive offset). A selected price below the
  explicit tick-aligned minimum price is refused, not silently moved.
- IOC: select the bid or a downward collar, rounded up so the limit never
  falls below the requested 0–50 bp price protection. A stricter hard
  floor may constrain the limit; a floor above the bid refuses the plan.
- The report gives exact limit notional and modeled 100 bp fee deduction
  and net proceeds assuming a full fill at the limit. Neither the fee
  estimate nor the proceeds are an authenticated venue guarantee.
- Inventory is caller-supplied and cannot establish actual sellable
  balances or reserve lots. Dedicated durable riskrt sell binding and
  settlement, View-only sell preview, and supervised live admission are
  later milestones. No short, margin or live sell capability is added.
- Existing buy policies and the legacy supervised cap are unchanged.

Run `bash scripts/sell_policy_demo.sh` for exact offline fixtures and
negative cases. The checker runs it automatically.

### Part 7D Batch 2 — Durable fixture sell inventory binding

The standalone riskrt adapter adds a distinct fictional sell scope and
normalizes only BTC-USD limit SELL orders: post-only GTC or non-post-only
IOC with the exact fixture grid. No existing buy path is changed.

- The Pauli binding commits the plan, inventory, market observation,
  logical identity, price floor, execution policy and exclusive deadline.
- Independent risk balances must match whole available lots (floor)
  and conservative settled exposure (ceiling). Riskrt independently
  assesses and reserves base lots; no buy cash reserve is created.
- One active reservation per fixture journal prevents parallel holds.
  Repeated, altered or expired approvals cannot be consumed.
- Fresh independent market and inventory observations must reproduce the
  same economics. The original risk policy and risk snapshot must remain
  exact and unexpired; a new snapshot is a new review, not silent refresh.
- Consumption retains the hold, including after process restart. No
  ledger posting, terminal release, prepared order or submission occurs.

Run `bash scripts/sell_risk_binding_demo.sh` after installing the matching
riskrt adapter. The fixture scope is separate from the package ledger and
cannot prove real account balances or authorize live sells.

## 9. Known Limitations

- Live IOC submission and live cancellation recovery remain unverified.
- Read-only observations are sequential, not atomic.
- Read-only checks do not reserve funds.
- Fee estimates do not guarantee realized commissions.
- Operator authorization is local, not cryptographically authenticated.
- Production authenticated riskrt approval remains open.
- Production ferrumdesk integration remains open.
- Background monitoring remains a future service milestone.
- Integrity checksums are not cryptographic signatures.
- Journal rotation, replication and automatic tail repair remain open.
- Venue-specific recovery semantics are not interchangeable.

Further failure testing includes:

- Ambiguous transport writes.
- Failure before outcome persistence.
- Storage exhaustion.
- Journal synchronization failure.
- Process termination during report persistence.
- Venue restart and epoch changes.
- Report retention exhaustion.
- Market-data sequence gaps.

## 10. Engineering Principles

Prefer:

- Single ownership of mutable execution state.
- Explicit lifecycle transitions.
- Fixed-point arithmetic.
- Bounded resource use.
- Deterministic recovery.
- Conservative transport classification.
- Auditable authorization.
- Fail-closed execution admission.

Latency improvements must preserve these invariants.

## 11. Documentation

- [Architecture](architecture.md)
- [Operations](operations.md)
- [Persistence](persistence.md)
- [Testing](testing.md)
- [Order preview](order-preview.md)
- [Supervised execution](supervised-execution.md)

Maintain this roadmap and the consolidated execution
guide rather than introducing separate documents
for every experimental milestone.



### Part 7D Batch 3 — View-only spot sell preview diagnostic

BTC-USD passive GTC (post-only) and marketable limit IOC use separate
preview-only typed payloads through the existing scoped View-only transport.
No submission conversion, client order ID, order creation or cancellation
is added. The buy preview and riskrt adapter remain unchanged.

The sell diagnostic requires exactly one active, ready BTC account scoped
to the expected portfolio. It refuses BTC holds, insufficient available
lots, wrong grid, stale or changed account/product/book observations and
price floors that cannot be honored. The observed available balance is
a diagnostic input, not proof of settled riskrt inventory or an absence
of all working orders. Collection is sequential, not atomic.

Exact full-size estimates require quote size = base size times estimated
average price, order total plus commission = quote size, commission at
most 100 bps, passive at limit and IOC average between sell limit and
observed bid. This is a conservative proposed SELL response contract,
not a venue guarantee: Coinbase's public schema does not establish
sell-specific total semantics. Missing, rounded, partial or ambiguous
estimates must fail closed pending separate authenticated investigation.

Run `bash scripts/sell_preview_diagnostic_demo.sh` for deterministic
offline captures, byte-identical independent replays and tamper refusal.
The `sell_preview_diagnostic` example also supports explicit
`--view-only PORTFOLIO passive|ioc BASE_SIZE BPS FLOOR NEW_PATH` with
the existing View-only key; do not invoke during automated validation.
Capture files contain private portfolio and account observations; keep
them private. SHA-256 and recomputation establish local integrity only,
not authenticated provenance, risk approval, reservation or execution.

### Part 7D Batch 4 — Durable synthetic spot sell settlement

Fixture-only BTC-USD passive GTC and marketable-limit IOC execution
uses the existing inventory reservation and single-use consumption.
Each scenario retains a claim, a durable send-start marker, an
independent fictional report, a Pauli lifecycle journal and a completion
receipt. Recovery requires the exact report and journal prefix; a
consumed approval with no marker or a marker with no report remains
unresolved. Duplicate execution, altered evidence and divergent journals
are refused. No venue transport is present.

Full, partial and zero fills enforce the sell limit and a fictional USD
commission of 50 bps within the modeled 100 bp fee envelope. A passive
order models subsequent takers at its resting price and explicitly
requests and confirms cancellation of any remainder. IOC uses fictional
arrival bids and confirms cancellation of unfilled lots. No live venue
liquidity or fee rate is inferred. Exact decimal subtraction checks
gross = commission + net and conservation of settled, available and
reserved BTC, including sub-lot inventory dust.

The modeled cash credit is net USD proceeds, **not** an actual wallet
balance. Modeled terminal inventory accounting returns only the
unfilled quantity to free inventory; the durable riskrt inventory
reservation remains consumed and held in full. No actual posting,
reservation release, authenticated preview, submission or cancellation
is performed. The next admission step must bind immutable, retained
sell preview evidence to this fixture workflow before consumption.

Run `bash scripts/sell_simulation_demo.sh` for six scenarios, independent
process recovery, identical receipts and unchanged journals on retries.

### Part 7D Batch 5 — Preview-bound spot sell admission (offline complete)

The synthetic BTC-USD sell workflow binds the exact retained, replayed
fixture diagnostic and operator controls to a separate proposal identity.
An independently supplied fictional settled/available inventory
observation must agree with the diagnostic's available quantity including
dust. Riskrt checks settled exposure rounded up and available lots rounded
down against the original snapshot. The identity commits to the exact
risk policy and snapshot via the canonical risk event codec; changing
even same-version inputs invalidates the binding.

Reserve only inside the reviewed window. Before consumption require
fresh independent book, permission, account and inventory observations
with the same economics and account scope, and exact original risk
inputs. A non-mutating risk registry trial precedes the attempt. The
durable claim and report contain the diagnostic digest, risk inputs
digest and retained admission observations. Recovery rechecks the
original diagnostic and risk identity and the exact journal prefix, not
the current clock. Consumed-but-unmarked and marked-but-unreported
attempts remain unresolved; they are never retried or inferred terminal.
Standalone simulation identities and existing evidence are unchanged.

Run `bash scripts/sell_preview_admission_demo.sh` for passive and IOC
full/partial/zero execution across independent processes, including
ambiguous interruptions. Terminal modeled proceeds and inventory are
not wallet postings. The actual durable sell hold remains consumed and
unreleased. View-only diagnostics are deliberately refused by this
fixture admission. No authenticated execution, actual sell settlement,
release or live authorization has been introduced.

This completes the planned offline Part 7D series. Part 8A next
generalizes the spot product contracts for ETH-USD, preserving BTC
behavior, fixed-point grids and existing evidence. SOL-USD and
derivative venue/contract onboarding remain separate milestones.

### Part 8A Batch 1 — Canonical offline spot product contracts

Recognize BTC-USD, ETH-USD, SOL-USD, ADA-USD, XRP-USD and LINK-USD
without treating recognition as execution eligibility. Only BTC and ETH
are admitted to the new offline product observation contract. Canonical
SPOT identity, base/quote currencies, online status, positive decimal
increments and minima, exact tick prices, whole displayed lots and
book freshness/spread are checked. Minimum base quantity is rounded
up to a whole lot. Public IOC restrictions and changes in the retained
contract are refused rather than silently reinterpreting quantities.
Authenticated flags, account scope and maximum order bounds are still
required by the later preview/preflight work; public metadata alone is
not sufficient.

The ETH fixture deliberately uses fictional non-unit increments and
a nonaligned minimum to exercise general fixed-point arithmetic.
These are not current venue specifications. No existing BTC planning,
preview, risk binding, journal identity or live submission behavior
changes. ETH planning and execution remain disabled in the existing
paths. Next: product-scoped offline passive and IOC buy/sell planners;
then diagnostic and risk binding; then durable replay/acceptance.
SOL, ADA, XRP and LINK are separate enablement milestones. Derivative
instruments require their own contract, settlement and risk lifecycle.

Run `bash scripts/spot_contract_demo.sh` for deterministic BTC/ETH
fixture output and explicit refusal of non-onboarded products or modes.

### Part 8A Batch 2 — Explicit product-scoped offline spot policies

A separate `SpotPlanning` observation requires a retained SpotContract,
a matching market snapshot at the supplied observation clock, and the
independent BTC/ETH offline policy allowlist. Validate unchanged economic
metadata, scope, flags and whole tick/lot book units before planning.
SOL, ADA, XRP and LINK remain disabled. The existing BTC-only planner
entry points and their preview/admission callers are unchanged; shared
internal arithmetic preserves BTC reports byte for byte.

Passive buy selects bid minus the existing rounded-up offset (zero joins
the bid); passive sell selects ask plus that offset. The same ten-tick
minimum applies to positive offsets. Refuse prices beyond hard bounds
without silently repricing. Marketable IOC buys/sells use the ask/bid,
a directionally rounded slippage collar and tick-aligned ceiling/floor.
Public post-only or limit-only flags conservatively prohibit IOC.

The offline USD budget includes the modeled 100 bp fee reserve with
cent rounding and maximal whole lots; the legacy $1 minimum and actual
observed quote/base minima both apply. Sells use independently supplied,
fresh, complete, settled and available base inventory; reject wrong
currency/product, dust-funded extra lots and nonaligned sell sizes.
Net proceeds are fictional, not wallet credits.

Run `bash scripts/spot_policy_demo.sh` for all eight BTC/ETH side/policy
combinations and deterministic replay. ETH increments, book and inventory
are synthetic fixtures, not current venue specifications. Planning
reports cannot establish authenticated preview, risk approval, holds,
settlement or execution authority. Next: product-scoped preview and
risk binding; durable ETH replay follows separately.

### Gate 4 | Planck wire v5 compatibility

- Batch 1: managed paper login with the canonical Following rules and
  durable venue floor in the client-ID journal. Keep EpochChanged and
  Gate 3 proof checks; no execution claim is retried on login refusal.
- Batch 2: Riskrt v5 peer compatibility and Faraday managed restart
  acceptance, including append-only floor verification and stale/twin
  negative controls. Gate 4 stays open pending integrated evidence.
- Resume Part 8A ETH fixture preview/risk binding after compatibility
  is established. Live trading remains independently authorized.

### Part 8A Batch 3 — Fixture ETH risk binding and recovery

Bind all four product-scoped ETH policies to an independently retained
synthetic contract, exact economics, a stable logical identity and the
riskrt durable registry. A separate reserved fixture portfolio and
adapter enforce ETH identity, increment and minimum checks. The existing
BTC adapters and live routes are unchanged.

Require a scoped lease, matching inventory and fee assumptions, fresh
observations and exact agreement between the planner and riskrt.
Reservations retain cash for buys and available settled lots for sells.
Single-use consumption rechecks the original approval and refreshed
observations; changed book, inventory or contract evidence is refused
rather than silently repriced. A recovered receipt does not release a
hold, create an order payload or authorize a send.

Run `bash scripts/eth_risk_binding_demo.sh` for all four policies,
fresh-process reservation/consumption replay and duplicate refusal.
These are synthetic test quantities, never authenticated ETH product
specifications or a live execution permit.

Next: ETH View-only preview and evidence binding, then durable execution
and terminal replay. Independently verify the existing supervised BTC
path before any new live authorization.

### Subsequent product and strategy milestones (planned)

- 8B: SOL-USD; 8C: ADA-USD; 8D: XRP-USD; 8E: LINK-USD.
- 8F: multi-asset spot acceptance and portfolio-wide hold/settlement
  isolation. Each asset must independently pass metadata, policy, risk,
  preview and recovery checks before consideration for live enablement.
- 9: derivative execution contracts, dated futures and perpetuals,
  collateral, funding, contract sizing, expiries and terminal settlement.
- Follow-on: Dirac-led entry/exit packages, protective orders and
  multi-leg spot/derivative spreads. Pauli must persist order and
  dependency identities, partial fills, cancel/replace races and
  uncertain hedge states; riskrt owns reservations and exposure limits.
  A contingent exit must never sell more than confirmed available
  inventory or create an unapproved position. Venue-native and
  locally managed contingencies need distinct failure/recovery proofs.

Venue eligibility, product availability and live execution authorization
are separately established; none is implied by fixture tests.

### Part 8A Batch 4 — ETH View-only preview diagnostics

A distinct ETH-USD request type uses the existing restricted preview
transport for passive and marketable-limit IOC buys and sells. It is
not a submission payload, and the existing BTC APIs and $25 live
pilot cap remain unchanged. Offline buy budgets are diagnostic only.
No live ETH route is enabled.

The diagnostic reuses product-scoped planning with actual observed
increments, not the synthetic grid hardcoded in the risk fixture.
Check public product rules, matching View-only portfolio permissions,
one exact active funding account (USD for buys, ETH for sells), no
observed holds, price bounds, venue minima/maxima and modeled fees.
Available ETH is a preview projection, not authoritative settlement.
Require a fresh book, matching retained book depth, unchanged account
identity and balance, and a second observation after the preview.
Do not silently reprice, resize, retry an order, or treat a changed
observation as successful evidence.

Require an internally consistent full-size estimate, exact decimal
arithmetic, clean errors/warnings, an estimated average within the
selected price bounds and commission within the modeled 100 bp
buffer. Buy total must equal gross plus fees; sell total must equal
gross less fees and the sell gross field is mandatory. The transport
accepts strings or plain decimal JSON numbers. Partial, rounded or
differently defined venue responses require separate review; these
diagnostics deliberately fail closed rather than guess their meaning.
No authenticated ETH response has been established by the fixtures.

Run `bash scripts/eth_preview_diagnostic_demo.sh` for four synthetic
policies, independent-process replay, exact deterministic bytes and
overwrite refusal. The example additionally exposes explicit
`--view-only PORTFOLIO KIND AMOUNT BPS BOUND NEW_PATH` for a separately
selected operator diagnostic, using the existing scoped View-only key
in `.env_dev`. It makes only the preview POST and read requests, and
never creates, cancels or modifies an order. No authenticated example
is exercised by the offline check. Do not put real account evidence
or credentials in Git.

Evidence is private, create-new, fsynced, bounded and replay-checked.
Its digest is not a signature or a proof of authentication. No risk
approval, reservation, settlement or trading authority is conferred.
Next: ETH synthetic execution, terminal recovery and preview-bound
admission. Gate 6C will separately replace retained REST market
observations with validated Maxwell quotes; preview and wallet scope
checks remain independent.

### Part 8A Batch 5 — Synthetic ETH execution and terminal evidence

Exercise all four ETH limit policies against explicitly fictional arrival
levels or later passive takers, not the retained public book's available
liquidity. Each policy has full, partial and zero-fill cases. Use the
fixture ETH tick and lot scales and a fictional 50 bp commission, checked
against the existing 100 bp modeled allowance. Preserve gross principal,
commission, net debit or credit, and exact fractional inventory including
the original dust. These outcomes are not predictions of venue fills.

The fixture lifecycle records a create-new claim, registration, durable
single-use risk consumption, send-start marker and retained synthetic
report. Recovery verifies the immutable reservation, exact report and
bounded journal prefix before appending missing lifecycle events. A passive
GTC remainder needs explicit fictional cancellation; IOC remainder is
canceled at terminal. A missing report is never regenerated, and altered,
torn or conflicting records are refused without repair. Existing terminal
receipts are replayed identically.

Hypothetical unused cash and unsold inventory are conserved through
terminal cancellation. Actual riskrt coverage remains consumed and active:
the receipt records reserved cash, held sell lots and pending buy lots.
Pauli has not applied any real or paper ledger posting or released any
durable reservation. Independent accounting admission and riskrt-owned
atomic posting/release remain separate from terminal evidence. No live
authority, authenticated transport or supervised cap changes are introduced.

Run `bash scripts/eth_simulation_demo.sh` for 12 independent exact
decimal settlement checks across fresh processes and refusal before
consumption, after consumption, and after the durable send marker.
Rust tests additionally check complete and interrupted recovery,
duplicate attempts, altered receipts and malformed journal prefixes.
Existing BTC suites remain part of the offline check.

Next: bind ETH fixture preview diagnostics to this execution admission
and recovery path without enabling live orders.

### Part 8A Batch 6 — Preview-bound ETH fixture admission

Complete the offline ETH milestone by binding a verified fixture diagnostic,
the exact full risk policy and snapshot (canonical riskrt codec digest), the
independent settled/available inventory and the selected logical order and
leg to the durable risk intent. Match all four preview order kinds, quantity,
limit, side, reserve and exact notional. A buy must match the independent USD
cash snapshot; a sell must match independent available base inventory.
Preview diagnostics do not establish settled balances or authenticated
provenance. Reject View-only captures here even if their digest is valid.

The admission wrapper retains the same logical order/approval IDs across
changed evidence, with a different fingerprint. After reservation require a
new book, product/permission/account observations and inventory, with unchanged
funding, economics, full reserved risk inputs and unexpired approval. Preflight
the risk registry without mutation before creating a claim. The wrapper owns
the bound proposal; generic fixture APIs refuse a preview-bound proposal.
The exact admission receipt is part of the retained claim/report. Recovery
uses the original admission time and observations, never a fresh submission,
and requires the retained diagnostic and exact consumed risk evidence.

Run `bash scripts/eth_preview_admission_demo.sh` for all four policy kinds,
full/partial/zero fill outcomes, exact independent decimal checks, equal
fresh-process recovery receipts, duplicate-refusal and ambiguous-prefix
negative controls. Tests also refuse changed digest, account, inventory, book,
risk inputs, expiry and tampered retained claims. Existing unbound fixtures
and BTC interfaces retain their original scope.

This closes Part 8A offline implementation **only after validation and
publication**. No authenticated ETH preview or live submission is established.
No ledger posting or risk reservation release is performed here. The existing
$25 supervised BTC live pilot remains isolated. Verify authoritative live
journal ownership and recovery before any separately authorized live test.
Next: Part 8B SOL, then ADA, XRP and LINK under explicit product contracts;
cross-asset acceptance, dated futures/perpetuals and multi-leg entry/exit
strategies require independent risk and venue acceptance. Gate 4 stays open
until Faraday completes the pinned distributed acceptance.
