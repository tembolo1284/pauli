# Pauli Roadmap

## 1. Purpose

Pauli is the durable execution gateway of the trading ecosystem.

It owns order submission, lifecycle state, execution evidence,
venue reconciliation, and deterministic recovery.

Strategy selection, valuation, risk authorization and
portfolio accounting have separate owners.

## 2. Execution Destinations

| Destination | Purpose | Status |
|---|---|---|
| Coinbase | Supervised real-money crypto spot execution | Live pilot pending |
| Planck | Controlled paper execution and recovery testing | Supervised submission implemented |
| Derivatives venues | Future relative-value and hedge execution | Planned |

Paper and live execution environments must remain isolated.

## 3. Coinbase

### 3.1 Implemented Capabilities

- Ed25519 authentication.
- Product and market observations.
- Account and order history.
- Exact instrument units.
- Local preflight and venue preview.
- Expiring operator authorization.
- Durable one-send claims and send-start markers.
- Portfolio locking.
- Submission outcome classification.
- Targeted order monitoring.
- Supervised cancellation.
- Terminal reconciliation.
- Durable completion evidence.
- Recovery-aware admission.

### 3.2 First Live Pilot

The operator has proposed a single crypto spot order with
a limit-price notional of approximately 25 USD.

The actual product, quantity, price, fees and authorization
must be established during pilot preparation.

The replacement read-only key has been verified with:

- View permission enabled.
- Trade permission disabled.
- Transfer permission disabled.

At the latest account observation, available USD was zero.
Funding and current balance verification remain prerequisites
for the proposed USD-denominated purchase.

A replacement trading key has not yet been requested.

### 3.3 Operational Readiness Checklist

1. Verify the latest source and regression results.
2. Verify read-only authentication and portfolio identity.
3. Obtain current product metadata and market observations.
4. Verify sufficient available cash including fees.
5. Inspect historical orders and unresolved execution claims.
6. Prepare the exact authorized order parameters.
7. Pass local preflight.
8. Pass Coinbase preview.
9. Create and verify a restricted trading key.
10. Recheck all applicable execution constraints.
11. Obtain explicit expiring operator approval.
12. Persist the one-send claim.
13. Perform one supervised submission attempt.
14. Observe and reconcile the execution outcome.

No actual order is authorized by this checklist.

Successful submission does not establish that the order filled.

Cancellation requires separate authorization and terminal
venue observation.

## 4. Planck

### 4.1 Adapter Foundations

- Explicit execution environment and scope.
- Configured symbol mappings.
- Exact historical instrument metadata.
- Checked fixed-width wire conversions.
- Day limit order encoding.
- Durable numeric client identifiers.
- Session identity and epoch validation.
- Report replay gap detection.

The adapter reuses the authoritative Planck Rust wire codec.

### 4.2 TCP and Report Persistence

- Bounded binary framing.
- Explicit loopback TCP login.
- Heartbeat transmission.
- Durable numbered execution reports.
- Exclusive report journal ownership.
- Chained record checksums.
- Recovery of the next report sequence.
- Conservative connection closure after framing failures.
- Mock venue integration tests.

### 4.3 Durable Order Registration

Registration retains the exact internal order identity,
numeric client ID, historical instrument units, metadata
version and wire representation.

Every registration includes its earliest eligible report
sequence.

Registration persists before publication.

It does not authorize an order or establish transmission.

### 4.4 Economic Reconciliation

Supported observations:

- Acceptance.
- Rejection.
- Incremental executions.
- Confirmed cancellation.
- Cancellation rejection.

The reconciler checks venue and client order identities,
registration boundaries, execution prices, incremental
quantity, remaining quantity and cancellation quantity.

Exact repeated executions are economically idempotent.

Conflicting observations prevent publication of the
reconciled order book.

Raw report evidence remains retained.

### 4.5 Supervised Paper Authorization

Each paper plan binds:

- Execution scope.
- Venue instance.
- Account and portfolio.
- Numeric session identity.
- Venue epoch.
- Exact durable order registration fingerprint.
- Numeric client order ID.
- Current report checkpoint.
- Creation and expiry timestamps.

The maximum initial authorization lifetime is 30 seconds.

The required operator confirmation contains the complete
paper plan digest.

A paper approval is supervised local authorization.

It is not an authenticated riskrt decision or a cryptographic
operator identity.

An approval becomes stale when the report checkpoint changes.

### 4.6 Durable Paper Send Claims

Before any order write, Pauli must:

1. Verify paper session identity.
2. Confirm report replay is complete.
3. Verify the current durable report checkpoint.
4. Validate exact order registration and allocation.
5. Validate the approved plan.
6. Verify known submission dispositions against claims.
7. Reject unexplained venue client ID high-water marks.
8. Enforce monotonically increasing claimed client IDs.
9. Reject unresolved earlier submission claims.
10. Persist the one-send claim.
11. Recheck approval expiration.
12. Perform at most one application-level TCP write attempt.

Claims are retained after failures and restarts.

An order ID cannot be reused because an approval expired
or a local write outcome could not be saved.

### 4.7 Paper Write Outcomes

| Outcome | Interpretation |
|---|---|
| NotSent | Claim exists; order write was not called |
| WriteCompleted | Complete message written to local socket |
| Uncertain | Delivery cannot be excluded |

WriteCompleted is not venue acceptance.

A missing write outcome does not release a claim.

An uncertain write is never automatically retried.

The local outcome and the result of saving it are returned
independently.

Terminal venue evidence may permit a distinct new client
order ID, subject to all other admission conditions.

### 4.8 Four-Journal Model

| Journal | Responsibility |
|---|---|
| ids.journal | Durable numeric client ID allocation |
| orders.journal | Exact registered order instructions |
| reports.journal | Numbered venue observations |
| claims.journal | One-send claims and local write outcomes |

The reconciled book is reconstructed from registration
and report evidence.

Submission admission additionally requires compatible
claim history.

The journals do not constitute an atomic cross-file
transaction. Administrative rollback, incorrect storage
selection, and replacement with another journal set remain
operational risks.

One authoritative journal set is required per paper
execution identity.

### 4.9 Current Paper Validation

Offline and local mock venue scenarios cover:

- Exact binary order transmission.
- Duplicate submission refusal.
- Report replay gating.
- Unexplained high-water mark refusal.
- Stale approval refusal.
- Earlier unresolved claim refusal.
- Terminal rejection followed by a distinct new order.
- Restart with durable claim recovery.
- Simulated missing write outcome.
- Economic fill and cancellation reconciliation.

Actual Planck matching-engine integration remains a separate
validation milestone.

### 4.10 Next Paper Milestones

1. Durable cancellation authorization.
2. Bind cancellation to accepted venue order identity.
3. Verify latest working quantity and order state.
4. Persist a separate one-cancel claim.
5. Transmit exactly one supervised cancellation request.
6. Retain uncertain cancellation outcomes.
7. Observe fills racing with cancellation.
8. Integrate with the actual Planck matching engine.
9. Execute the ten-lot, four-filled, six-cancelled scenario.
10. Verify disconnect and restart recovery.
11. Publish reconciled events to downstream consumers.

## 5. riskrt Integration

riskrt owns portfolio risk state, pre-trade limits,
reservations and approval decisions.

The standalone integration under integrations/riskrt
provides an approval handoff foundation.

Remaining production requirements include:

- Authenticated authorization contract.
- Durable approval consumption.
- Reservation retention during uncertainty.
- Partial execution feedback.
- Terminal execution feedback.
- Idempotent portfolio updates.
- Cross-system recovery and reconciliation.

Local operator authorization must not be represented as
authenticated riskrt approval.

## 6. Ecosystem Integration

| Project | Role |
|---|---|
| Dirac | Research, strategies and execution proposals |
| ferrumquant | Valuation, sensitivities and hedge calculations |
| cuPricer | Accelerated numerical valuation |
| Maxwell | Market data and market-state observations |
| riskrt | Risk approval and portfolio risk state |
| Pauli | Durable execution and reconciliation |
| Planck | Controlled matching and paper execution |
| ferrumdesk | Execution accounting and reporting |
| ferrumlog | Operational and audit logging |
| Faraday | Integration testing and deployment |

Downstream publication must carry stable scoped execution
identifiers and permit idempotent consumption.

## 7. Future Multi-Leg Execution

Multi-leg execution is not inherently atomic.

Future crypto relative-value strategies require:

- Parent and child order intentions.
- Independent spot and derivative legs.
- Partial fills.
- Temporary unhedged exposure.
- Approved hedge completion.
- Collateral and margin checks.
- Recovery of interrupted strategies.

Pauli must not invent compensating trades or retry
uncertain submissions automatically.

## 8. Operational Limitations

### 8.1 Planck

- Loopback TCP only.
- No production endpoint authentication.
- No background heartbeat scheduler.
- No automatic reconnect.
- No automatic recovery across changed epochs.
- One unresolved paper submission at a time.
- Cancellation transmission not yet implemented.
- Conservative blocking after unexplained evidence.
- Historical journal sets must be retained.
- Monotonic wall-clock behavior is assumed for approval
  timestamps; backward clock observations are rejected.

TCP timeouts apply to individual blocking socket operations.

### 8.2 Persistence

- Bounded journals.
- No automatic rotation or compaction.
- No automatic tail repair.
- Cooperative file locking.
- Directory synchronization intended for Unix.
- Checksums detect corruption, not malicious rewriting.
- Complete record deletion requires independent evidence
  to detect reliably.

### 8.3 Production Integration

- No autonomous strategy execution.
- No fully authenticated riskrt production handoff.
- No production derivative execution adapter.
- No complete multi-leg execution coordinator.
- No automatic release of uncertain execution claims.

## 9. Validation

Workspace:

    cargo fmt --all

    cargo check --offline --workspace --all-targets --locked

    cargo test --offline --workspace --locked

    cargo clippy --offline --workspace --all-targets \
        --locked -- -D warnings

Planck:

    cargo test --offline -p pauli-planck --locked

    cargo run --offline -p pauli-planck \
        --example report_recovery --locked

    cargo run --offline -p pauli-planck \
        --example reconciled_order --locked

    cargo run --offline -p pauli-planck \
        --example paper_approval --locked

Coinbase live feature:

    cargo test --offline -p pauli-submit \
        --features live-trading --locked

Compilation and testing never authorize submission.

## 10. Related Documentation

- [Architecture](architecture.md)
- [Persistence](persistence.md)
- [Operations](operations.md)
- [Testing](testing.md)
- [Supervised Execution](supervised-execution.md)
