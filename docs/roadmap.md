# Pauli Roadmap

## 1. Purpose

Pauli owns durable execution, submission evidence,
order lifecycle, reconciliation and restart recovery.

Strategy, valuation, risk authorization and portfolio
accounting have separate owners.

## 2. Execution Destinations

| Destination | Purpose | Status |
|---|---|---|
| Coinbase | Supervised real-money crypto spot | Live pilot pending |
| Planck | Controlled paper execution | Supervised submission and cancellation |
| Derivatives venues | Future relative-value execution | Planned |

Paper and live execution must remain isolated.

## 3. Coinbase

### 3.1 Implemented Capabilities

- Ed25519 authentication.
- Product and market observations.
- Authenticated accounts and order history.
- Exact instrument units and order preparation.
- Local preflight and venue preview.
- Expiring operator authorization.
- Durable one-send claims and send-start markers.
- Portfolio locking.
- Conservative submission outcome classification.
- Targeted order monitoring.
- Supervised cancellation.
- Terminal reconciliation and completion evidence.
- Recovery-aware portfolio admission.

### 3.2 First Live Pilot

The operator has proposed a single crypto spot order with
approximately 25 USD of limit-price notional.

The actual product, price, quantity and fees must be
established during pilot preparation.

Replacement read-only credentials have been verified with:

- View enabled.
- Trade disabled.
- Transfer disabled.

The latest observed available USD balance was zero.

Funding and current balance verification remain
prerequisites for the proposed USD-denominated purchase.

A replacement trading key has not yet been requested.

### 3.3 Operational Readiness

1. Review latest source and regression results.
2. Verify read-only credentials and portfolio identity.
3. Inspect existing order and execution history.
4. Obtain fresh product and market observations.
5. Verify sufficient available cash including fees.
6. Prepare the exact order.
7. Pass local preflight and Coinbase preview.
8. Verify that no unresolved claims block admission.
9. Create and verify a restricted trading key.
10. Recheck execution constraints.
11. Obtain explicit expiring operator approval.
12. Persist the one-send claim.
13. Perform one supervised submission.
14. Observe and reconcile the venue outcome.

This checklist does not itself authorize an actual order.

An accepted order is not necessarily filled.

Cancellation requires separate authorization and subsequent
terminal venue observation.

## 4. Planck Paper Execution

### 4.1 Venue Adapter

- Explicit execution scope.
- Numeric symbol mapping.
- Historical instrument metadata and units.
- Checked wire conversions.
- Day limit order encoding.
- Durable numeric client order identifiers.
- Session and epoch validation.
- Report replay gap detection.

The adapter reuses Planck's authoritative Rust wire codec.

### 4.2 TCP Session

- Explicit loopback TCP connections.
- Bounded message framing and decoding.
- Login identity verification.
- Heartbeat transmission.
- Durable report observation.
- Manual reconnect and replay.
- Conservative connection closure after I/O,
  framing or persistence failure.

### 4.3 Order Registration

Registration binds the exact internal and wire order
representations, historical instrument metadata,
execution scope and earliest report boundary.

Registration precedes transmission.

Registration is not execution authorization or evidence
that an order was transmitted.

### 4.4 Economic Reconciliation

The reconciler processes:

- Order acceptance.
- Order rejection.
- Incremental executions.
- Confirmed cancellations.
- Cancellation rejections.

Validation includes:

- Client and accepted venue order identity.
- Registration and report boundaries.
- Exact execution quantities.
- Remaining open quantity.
- Buy and sell limit-price enforcement.
- Execution identifier consistency.
- Confirmed cancellation quantities.
- Compatible lifecycle transitions.

Identical repeated executions are economically idempotent.

Conflicting observations block publication.

Raw report evidence remains retained.

The reconciled book can be reconstructed at the current
checkpoint or an earlier report boundary.

Historical reconstruction never changes authoritative
journal contents or recovery cursors.

### 4.5 Supervised Paper Order Submission

A paper submission plan binds:

- Execution scope and environment.
- Session identity and epoch.
- Exact registered order fingerprint.
- Numeric client order ID.
- Report checkpoint.
- Authorization creation and expiry.

A durable one-send claim is synchronized before the
transport write.

The authorization is rechecked after persistence and
before transmission.

Earlier unresolved claims block new order submission.

Numeric wire client order IDs must increase monotonically.

### 4.6 Local Write Outcomes

| Outcome | Interpretation |
|---|---|
| NotSent | Durable claim exists; order write not invoked |
| WriteCompleted | Bytes reached the local socket |
| Uncertain | Partial or complete delivery cannot be excluded |

A successful local write is not proof of venue acceptance.

Missing write outcomes and uncertain responses never
release a claim or justify automatic retransmission.

Observed transport outcomes are returned independently
of their subsequent persistence result.

### 4.7 Supervised Cancellation

Cancellation authorization binds:

- Original durable submission claim digest.
- Internal numeric client order ID.
- Accepted venue order ID.
- Paper execution identity and epoch.
- Observed remaining quantity.
- Exact report boundary.
- Creation and expiry timestamps.

Only observed working or partially filled orders can
prepare cancellation plans.

An order registration alone cannot authorize cancellation.

A cancellation plan becomes stale when the observed
report checkpoint changes.

A separate durable one-cancel claim is synchronized
before cancellation transmission.

The transport writes a Planck CancelOrder message
containing the accepted venue order ID.

No automatic cancellation retry is permitted.

The initial policy permits only one cancellation claim
per accepted venue order.

A venue cancellation rejection does not release that
claim.

### 4.8 Cancellation and Fill Races

A cancellation request can race with further executions.

Example:

- Original order: ten lots.
- Executed before cancellation approval: four lots.
- Observed open quantity: six lots.
- Additional racing execution: two lots.
- Confirmed cancellation: four lots.
- Terminal executed quantity: six lots.
- Terminal cancelled quantity: four lots.
- Terminal open quantity: zero.

The quantity outstanding at approval is not necessarily
the quantity eventually cancelled.

A complete fill can occur before the cancellation is
processed.

Cancellation rejection and order terminal status are
separate observations.

A venue-initiated disconnect cancellation may establish
terminal order state without proving that an explicit
cancellation request was accepted.

### 4.9 Cancellation Inspection

Cancellation disposition is classified independently
from economic order state:

| Disposition | Meaning |
|---|---|
| Unobserved | No explicit cancellation response recorded |
| NotSent | Durable claim exists but no write was invoked |
| Confirmed | User-requested cancellation observed |
| Rejected | Venue cancellation rejection observed |

A terminal order can have an unobserved or rejected
cancellation disposition.

Conflicting cancellation responses, foreign venue order
identifiers and responses preceding durable claims block
cancellation inspection.

Historical cancellation authorization is validated against
the report boundary at which it was created, rather than
the later terminal order state.

### 4.10 Five-Journal Model

| Journal | Responsibility |
|---|---|
| ids.journal | Numeric client ID allocation |
| orders.journal | Exact registered order instructions |
| reports.journal | Numbered venue reports |
| claims.journal | Order submission claims and write outcomes |
| cancels.journal | Cancellation claims and write outcomes |

The journals must share consistent execution identity
and compatible histories.

Economic reconciliation is a deterministic projection.

Each claim remains durable even when outcome persistence
fails.

Submission and cancellation claims retain independent
one-attempt restrictions.

Cancellation inspection validates cancellation history
separately from submission admission.

For new executions initialize all five journals before
receiving report history. Do not initialize a replacement
cancellation journal over an existing historical session.

The five journals are not an atomic cross-file transaction.

Administrative rollback, incorrect journal selection and
replacement with another journal set remain operational
risks.

### 4.11 Current Validation

Local fictional venue tests cover:

- Exact order transmission.
- Duplicate submission refusal.
- Replay gating.
- Stale approval rejection.
- Unexplained venue high-water marks.
- Unresolved submission claim admission.
- Exact cancellation transmission.
- Stale cancellation approval rejection.
- Duplicate cancellation refusal.
- Cancellation rejection.
- Additional fills racing with cancellation.
- Full fill before cancellation response.
- Disconnect-induced cancellation.
- Historical order reconstruction.
- Cancellation claim recovery.
- Missing cancellation outcome recovery.
- Conflicting cancellation responses.

These tests do not establish actual C++ matching-engine
integration.

### 4.12 Next Milestones

1. Configure a dedicated local Planck paper venue.
2. Verify authoritative venue session identity.
3. Establish the initial report checkpoint.
4. Initialize the authoritative five-journal set.
5. Register a controlled paper order.
6. Submit one authorized binary order.
7. Send a controlled contra order through a separate
   paper test client.
8. Observe and reconcile a partial execution.
9. Approve and transmit cancellation.
10. Observe confirmed cancellation.
11. Restart Pauli and recover the complete execution.
12. Exercise disconnect-generated cancellations.
13. Validate replay and identity recovery.
14. Publish idempotent execution evidence downstream.
15. Integrate the deterministic scenario into Faraday.

## 5. riskrt Integration

riskrt owns risk approvals, reservations, exposure
limits and authoritative portfolio risk state.

Pauli owns venue submission and execution evidence.

Production work remaining:

- Authenticated authorization contract.
- Durable approval consumption.
- Reservation retention during execution uncertainty.
- Partial execution feedback.
- Terminal execution feedback.
- Idempotent portfolio application.
- Cross-system restart reconciliation.

Operator confirmation is supervised local authorization,
not authenticated riskrt approval.

## 6. Ecosystem Integration

| Project | Role |
|---|---|
| Dirac | Strategy proposals and research |
| ferrumquant | Valuation and hedge calculations |
| cuPricer | Accelerated numerical valuation |
| Maxwell | Market data and market-state observation |
| riskrt | Risk approval and portfolio risk state |
| Pauli | Durable venue execution |
| Planck | Controlled matching and paper execution |
| ferrumdesk | Execution accounting and reporting |
| ferrumlog | Operational and audit logging |
| Faraday | Integration testing and deployment |

Downstream execution events require stable identifiers,
execution scope, venue identity and idempotent consumers.

## 7. Multi-Leg Execution

Future relative-value strategies require:

- Parent and child order intentions.
- Independent spot and derivative legs.
- Partial fills.
- Temporary unhedged exposure limits.
- Approved hedge completion.
- Margin and collateral controls.
- Recovery of incomplete strategies.

Multi-leg execution is not atomic.

Pauli must not invent compensating trades or retry
uncertain submissions automatically.

## 8. Known Limitations

- Loopback-only Planck transport.
- No production endpoint authentication.
- No background heartbeat scheduler.
- No automatic reconnection or epoch recovery.
- One unresolved paper submission at a time.
- One cancellation claim per accepted order.
- No automatic cancellation retry.
- Separate submission and cancellation admission histories.
- Bounded append-only journals.
- No automatic compaction or truncation repair.
- Cooperative file locking.
- Unix-oriented directory synchronization.
- Checksums are not cryptographic writer authentication.
- Complete record deletion requires independent evidence.
- Historical reconstruction replays stored reports.
- No full production riskrt authorization contract.
- No production derivatives execution adapter.
- No multi-leg execution coordinator.

## 9. Validation

Standard workspace commands:

    cargo fmt --all

    cargo check --offline --workspace --all-targets --locked

    cargo test --offline --workspace --locked

    cargo clippy --offline --workspace --all-targets \
        --locked -- -D warnings

Paper integration examples:

    cargo run --offline -p pauli-planck \
        --example reconciled_order --locked

    cargo run --offline -p pauli-planck \
        --example paper_approval --locked

    cargo run --offline -p pauli-planck \
        --example paper_cancel_approval --locked

Coinbase feature regression:

    cargo test --offline -p pauli-submit \
        --features live-trading --locked

Compiling or testing a live feature does not authorize
submission.

## 10. Related Documentation

- [Architecture](architecture.md)
- [Persistence](persistence.md)
- [Operations](operations.md)
- [Testing](testing.md)
- [Supervised Execution](supervised-execution.md)
