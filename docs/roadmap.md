# Pauli Roadmap

## 1. Mission

Pauli is the durable execution gateway for the trading ecosystem.

It owns:

- Order submission.
- Execution authorization enforcement.
- Venue connectivity.
- Order lifecycle management.
- Execution reconciliation.
- Cancellation.
- Restart and crash recovery.
- Verified execution evidence.

Pauli does not originate strategies, determine fair value,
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
| ferrumdesk | Positions, accounting and execution reporting |
| ferrumlog | Structured operational and audit logging |
| Faraday | Infrastructure, deployment and integration testing |

Each project owns its authoritative state.

Cross-project communication should use explicit,
versioned contracts.

## 3. Implemented Foundations

### Execution Core

- Fixed-point quantities and prices.
- Order lifecycle transitions.
- Execution deduplication.
- Durable journals.
- Checkpoint integrity validation.
- Deterministic recovery.
- Cumulative execution reconciliation.

### Coinbase Adapter

- Ed25519 authentication.
- Public product discovery.
- Market observations.
- Authenticated account observations.
- Historical order and fill retrieval.
- Targeted venue-order lookup.
- Client-order-ID recovery.
- Local preflight.
- Venue order preview.
- Feature-gated live submission.
- Targeted cancellation and monitoring.

### Supervised Execution

- Exact-payload approval.
- Approval expiry.
- Cooperative portfolio ownership.
- Durable one-send claims.
- Final account and product checks.
- Accepted, declined and uncertain outcome classifications.
- Preservation of observed outcomes when persistence fails.
- Historical monitoring independent of approval expiry.
- Terminal settlement evidence.
- Recovery-aware portfolio admission.

Local operator authorization remains distinct from
authenticated external riskrt authorization.

### Planck Paper Execution

- Binary order-entry protocol integration.
- Durable client identity.
- Session login and resume.
- Monotonic client-order identifiers.
- Durable submission and cancellation claims.
- Report persistence and sequence validation.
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

### Client Interruption and Crash Laboratories

The interruption and abrupt process-failure laboratories
exercise recovery of missing venue reports.

The abrupt-failure scenario uses an independent UDP
market-data observation to establish that an order is
resting before terminating the client process.

The intended terminal state is:

| Quantity | Lots |
|----------|------|
| Submitted | 10 |
| Executed | 0 |
| Cancelled | 10 |
| Remaining open | 0 |

Recovery must not resend the order.

The control client remains untouched.

Only the affected report journal may grow during recovery.

Independent verification must not mutate any journal.

Planck-specific disconnect cancellation guarantees must
not be assumed to apply to Coinbase.

## 4. Immediate Milestone: Coinbase Pilot

The first supervised real order is the current priority.

Further broad infrastructure development should not
unnecessarily delay this milestone once its specific
readiness requirements have been satisfied.

### 4.1 Pilot Scope

- Single spot order.
- BTC-USD or ETH-USD.
- Post-only limit buy.
- Good-till-cancelled behavior.
- Exact quantity and limit price.
- Explicit operator authorization.
- No automatic replacement or resubmission.

The rehearsal supports up to 25 USD of modeled cash
requirement, including the modeled fee reserve.

The precise budget and product are operator inputs.

The 1% fee reserve is a conservative application policy,
not a guaranteed fee schedule.

### 4.2 Read-Only Account Preparation

    chmod 600 .env_dev

    bash scripts/coinbase_pilot_readonly.sh BTC-USD

The read-only preparation script verifies:

- Public product observations.
- View-only authentication.
- Available account balances.
- Credential file protection.
- Git ignore and tracking status.

A successful observation does not authorize a trade.

The Cargo offline option concerns dependency access.
The Coinbase examples still make their intended
runtime network requests.

### 4.3 Budget-Based Preview

The existing market_preview example supports
explicit USD cash budgets.

The sizing workflow:

1. Observe the current instrument increments.
2. Observe the current market.
3. Select a passive limit under the application policy.
4. Calculate the maximum eligible whole-lot quantity.
5. Round limit notional upward to cents.
6. Round the modeled fee reserve upward to cents.
7. Check available quote currency.
8. Request venue preview.
9. Persist the resulting evidence.

The order payload must remain unchanged after review.

### 4.4 Authenticated Read-Only Rehearsal

The pilot review module verifies retained preview
integrity and exact cash requirements.

The review is always OfflineOnly.

The rehearsal launcher:

    bash scripts/coinbase_pilot_rehearsal.sh \
        BTC-USD 25.00 "$CLAIM_DIR" "$LOCK_DIR"

The supplied claim and lock directories must be the
persistent directories intended for real execution.

Never create alternative empty directories to bypass
unresolved execution evidence.

The rehearsal:

- Precompiles both required Rust examples.
- Collects fresh market-aware preview evidence.
- Checks the modeled cash budget.
- Acquires the portfolio lease.
- Examines the live portfolio admission state.
- Rejects unresolved local attempts.
- Rejects previously claimed client-order identifiers.
- Validates View-only credential scope.
- Checks for existing open destination orders.
- Requests a fresh preview of the unchanged payload.
- Verifies available USD and modeled fees.
- Exercises the existing final snapshot validator.
- Saves a rehearsal report.

The snapshot validator uses an in-memory OfflineOnly
test approval and Simulator transport mode.

No submission transport is invoked.

No order or cancellation claim is created.

The portfolio lock file may be created as part of
cooperative portfolio ownership.

Rehearsal artifacts are retained under:

    artifacts/coinbase-pilot-rehearsal/

A successful report is observational evidence, not a
live approval, reservation, or promise of execution.

The new rehearsal requires validation against the
actual Coinbase account.

### 4.5 Trading Key Verification

Only after the read-only preparations are satisfactory,
prepare separate trading credentials.

Required properties:

- View permission.
- Trade permission.
- No Transfer permission.
- Intended portfolio scope.
- No credential reuse following exposure.

Verify using:

    cargo run --offline --locked \
        -p pauli-submit \
        --features live-trading \
        --example live_key_check \
        -- .env_dev

This command checks credentials and portfolio agreement.
It does not request order creation.

### 4.6 Exact Live Approval

The live order must originate from a new, fresh preview.

A previous OfflineOnly review cannot be promoted into
a SupervisedLive authorization.

The supervised operator approval must bind:

- Exact product.
- Exact side.
- Exact base quantity.
- Exact limit price.
- Post-only behavior.
- Portfolio identity.
- Client-order identity.
- Retained execution units.
- Preview evidence.
- Plan digest.
- Expiration.
- Explicit operator confirmation.

The rehearsal cash budget is not a new persisted
live-order approval field.

The existing live adapter independently checks the
approved notional, fee policy and current balances.

A successful rehearsal alone must never trigger submission.

### 4.7 Live Submission

Before submission:

- Verify current portfolio ownership.
- Verify trading and read-only permissions.
- Verify portfolio scope agreement.
- Verify durable admission.
- Verify current product status.
- Verify current execution increments.
- Verify available balance.
- Verify passive limit behavior.
- Obtain a clean fresh preview.
- Verify approval freshness.
- Persist the one-send claim.
- Persist the send-start marker.

Only the explicitly supervised submission path may
invoke Coinbase order creation.

Approval expiration requires fresh preparation.

It must not be bypassed by extending timestamps manually.

### 4.8 Post-Submission Monitoring

An accepted order is not a confirmed fill.

After acceptance:

- Preserve the venue order identity.
- Monitor observed order state.
- Reconcile cumulative fills.
- Preserve partial-fill state.
- Verify terminal execution evidence.
- Record durable completion.

If submission is uncertain:

- Retain the original claim.
- Reconcile by client-order identity.
- Do not automatically retransmit.
- Block incompatible new execution.

If cancellation is separately authorized:

- Target the saved venue order identifier.
- Persist cancellation intent before transport.
- Treat acknowledgement as provisional.
- Continue observing terminal status and racing fills.

## 5. Execution Invariants

1. Persist claims before transport.
2. Never remove existing claims to enable another attempt.
3. Treat ambiguous responses as uncertain.
4. Never equate acceptance with execution.
5. Never equate cancellation acknowledgement with cancellation.
6. Independently reconcile all fills.
7. Verify order, client, product and portfolio identity.
8. Preserve cumulative quantity and value consistency.
9. Preserve observed venue outcomes after storage failure.
10. Recover durable state before admitting new execution.
11. Never reuse a previously claimed client-order identity.
12. Never infer rejection from venue silence.
13. Require explicit authorization for additional live actions.
14. Never assume an offline demonstration authorizes a live trade.

## 6. Credential and Artifact Protection

- Keep credentials outside Git.
- Reject tracked credential files.
- Use restricted file permissions.
- Retain execution evidence in ignored artifact directories.
- Do not print credential values.
- Do not reuse exposed credentials.
- Do not delete evidence to clear an admission failure.

A Git ignore check does not remove earlier commits.

Portfolio locks coordinate cooperating Pauli processes,
not every application or manual account action.

## 7. Subsequent Development Priorities

### Priority 1: Complete the First Coinbase Pilot

- Validate the pilot rehearsal.
- Verify actual account and product observations.
- Verify a new trading key.
- Prepare a fresh exact-payload approval.
- Perform a separately authorized single-order submission.
- Monitor and reconcile the order.
- Verify terminal completion and restart recovery.

### Priority 2: Unified Execution Operations

- Consolidated operational CLI.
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
- Reservation lifecycle reconciliation.
- Exposure and position reconciliation.

Offline integration does not establish production
authorization.

### Priority 4: Market Data and Accounting

- Validated Maxwell observations.
- Sequence and freshness enforcement.
- Durable execution publication to ferrumdesk.
- Cash, position and fee reconciliation.
- Structured ferrumlog events.
- Cross-project deployment through Faraday.

### Priority 5: Multi-Leg Execution

- Strategy and individual leg identities.
- Quantity and notional tracking per leg.
- Independent venue order identities.
- Temporary unhedged exposure.
- Partial-fill handling.
- Hedge-completion instructions.
- Riskrt exposure limits.
- Explicit recovery and unwind policies.

Multi-leg execution is not atomic unless the destination
provides an actual atomic execution guarantee.

### Priority 6: Crypto Derivatives

- Dated futures.
- Perpetual futures.
- Funding observations.
- Margin and collateral controls.
- Derivative position reconciliation.
- Basis and carry execution.

Valuation belongs to ferrumquant.

Risk limits belong to riskrt.

Strategy selection belongs to Dirac.

Execution belongs to Pauli.

## 8. Known Limitations

- The first supervised real Coinbase order is unexercised.
- Rehearsal observations are sequential, not atomic.
- Read-only checks do not reserve funds.
- Modeled fee reserves are not guaranteed commissions.
- The rehearsal does not establish trading-key eligibility.
- Authenticated production riskrt approval remains open.
- Production ferrumdesk integration remains open.
- Background monitoring remains a future service milestone.
- Integrity checksums are not cryptographic signatures.
- Venue recovery semantics are not interchangeable.

Further failure testing includes:

- Ambiguous transport writes.
- Failure before outcome persistence.
- Storage exhaustion.
- Journal synchronization failure.
- Report persistence interruption.
- Venue restart and epoch changes.
- Report retention exhaustion.
- Market-data sequence gaps.

## 9. Engineering Principles

Prefer:

- Single ownership of mutable state.
- Explicit lifecycle transitions.
- Fixed-point arithmetic.
- Bounded resource use.
- Deterministic recovery.
- Conservative transport classification.
- Auditable authorization.
- Fail-closed execution admission.

Latency improvements must preserve these invariants.

## 10. Documentation

- [Architecture](architecture.md)
- [Operations](operations.md)
- [Persistence](persistence.md)
- [Testing](testing.md)
- [Order preview](order-preview.md)
- [Supervised execution](supervised-execution.md)

Maintain this roadmap and the consolidated execution
guide rather than introducing separate documents for
every experimental milestone.

