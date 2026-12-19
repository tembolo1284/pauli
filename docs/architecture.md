# Pauli Architecture

## 1. Purpose

Pauli is the durable execution gateway of the trading ecosystem.

It translates authorized trading intentions into destination
orders, retains evidence of external side effects, monitors
execution, reconciles outcomes, and supports restart recovery.

Pauli does not select trades or calculate portfolio valuations.

The initial production destination is Coinbase Advanced Trade.
Planck is the controlled paper execution destination.

The current implementation consists primarily of Rust libraries
and supervised examples. It is not yet an autonomous trading
service.

## 2. Ecosystem Context

```mermaid
flowchart TD
    Q["ferrumquant / cuPricer"] --> D["Dirac"]
    M["Maxwell"] --> D
    M --> R["riskrt"]
    Q --> R

    D --> R
    R --> P["Pauli"]

    P --> C["Coinbase"]
    P --> V["Planck"]

    C --> E["Execution observations"]
    V --> E
    E --> P

    P --> R
    P --> F["ferrumdesk"]
    P --> L["ferrumlog"]

    A["Faraday"] -.-> P
    A -.-> V
    A -.-> M
```

This diagram represents the intended architecture, not a claim
that every integration has been implemented.

| Component | Responsibility |
|---|---|
| Dirac | Research, strategy evaluation, proposals |
| ferrumquant | Valuation, pricing, sensitivities |
| cuPricer | Accelerated numerical pricing |
| riskrt | Pre-trade approval, reservations, authoritative risk and portfolio state |
| Pauli | Durable execution, order state, reconciliation |
| Planck | Deterministic matching and paper execution |
| Maxwell | Market data, sequencing, book construction |
| ferrumdesk | Execution accounting, blotters, reporting and operator workflows |
| ferrumlog | Centralized operational and audit logging |
| Faraday | Deployment, infrastructure and integration tests |

Pauli must not invent a strategy decision, increase an approved
quantity, or treat its local execution records as the
authoritative portfolio ledger.

Execution events are the inputs to downstream portfolio and
accounting updates.

## 3. Workspace

| Crate | Responsibility |
|---|---|
| pauli-core | Order types, instruments, lifecycle, execution deduplication and journal |
| pauli-coinbase | Coinbase authentication, read APIs and venue representations |
| pauli-reconcile | Venue observations and execution normalization |
| pauli-recovery | Verified recovery checkpoints |
| pauli-intent | Intent fingerprints, exact decimal arithmetic and preflight |
| pauli-submit | Supervised plans, approvals, claims, submission and cancellation |
| pauli-planck | Planck wire translation, numeric identifiers and session recovery |

The riskrt integration is maintained separately under
`integrations/riskrt`.

### 3.1 Dependency Direction

```mermaid
flowchart TD
    PLANCK["pauli-planck"]
    WIRE["planck-wire"]
    SUBMIT["pauli-submit"]
    INTENT["pauli-intent"]
    RECOVERY["pauli-recovery"]
    RECONCILE["pauli-reconcile"]
    COINBASE["pauli-coinbase"]
    CORE["pauli-core"]

    PLANCK --> WIRE
    PLANCK --> SUBMIT
    PLANCK --> CORE

    SUBMIT --> INTENT
    SUBMIT --> RECOVERY
    SUBMIT --> RECONCILE
    SUBMIT --> COINBASE
    SUBMIT --> CORE

    INTENT --> CORE
    INTENT --> COINBASE
    RECOVERY --> RECONCILE
    RECOVERY --> CORE
    RECONCILE --> COINBASE
    RECONCILE --> CORE
    COINBASE --> CORE
```

The core crate performs no network operations.

Coinbase trading operations remain feature-gated.

The Planck adapter depends on the existing Rust implementation
of the Planck binary protocol. Pauli must not maintain a competing
copy of that protocol.

## 4. Execution Identity and Isolation

Every execution request belongs to an explicit execution scope.

The scope identifies:

- Venue.
- Execution environment.
- Venue instance.
- Account.
- Portfolio.

Supported environments distinguish offline simulation, paper
execution, and live execution.

An internal client order identifier is interpreted within its
execution scope.

Destination adapters must reject mismatched scope, instrument
metadata, metadata versions, and unsupported instructions.

Paper execution must never transition implicitly into live
execution.

A scope describes an execution destination. It does not itself
establish permission to send an order.

## 5. Numeric Representation

All order quantities and prices use exact integer units.

- Quantity: integer lots.
- Price: integer ticks.
- Instrument metadata defines the corresponding economic units.
- Decimal increments may have up to 18 decimal places.

No floating-point quantity or price may enter the execution
state machine.

For example:

| Field | Example |
|---|---|
| Instrument | CRYPTO:SPOT:BTC:USD |
| Coinbase product | BTC-USD |
| Quantity increment | 0.00000001 BTC |
| Price increment | 0.01 USD |
| 1000 lots | 0.00001000 BTC |
| 9000000 ticks | 90000.00 USD |

Destination-specific integer widths must be checked before
encoding.

An adapter must reject overflow, unsupported instructions,
incorrect increments and incompatible instrument mappings.

Planck symbol IDs are configured mappings. They do not encode
economic units.

## 6. Order Lifecycle

```mermaid
stateDiagram-v2
    [*] --> Created
    Created --> PendingSubmit
    PendingSubmit --> Working
    PendingSubmit --> SubmissionUnknown
    PendingSubmit --> Rejected
    SubmissionUnknown --> Working
    SubmissionUnknown --> Rejected
    Working --> PartiallyFilled
    Working --> Filled
    PartiallyFilled --> Filled
    Working --> PendingCancel
    PartiallyFilled --> PendingCancel
    PendingCancel --> Working
    PendingCancel --> PartiallyFilled
    PendingCancel --> Cancelled
    Working --> Cancelled
    PartiallyFilled --> Cancelled
    PendingCancel --> Filled
    Cancelled --> Filled: late complete fill
```

The diagram illustrates common transitions. The lifecycle
implementation remains authoritative.

Registration is not submission.

Acceptance is not execution.

A transport timeout does not imply rejection.

A cancellation request or acknowledgment does not establish
terminal cancellation.

Fills can race with cancellation.

Execution IDs are deduplicated. An identical repeated execution
does not change state. A repeated ID with conflicting economic
details is an error.

Total filled quantity must not exceed the registered quantity.

## 7. Durable Execution State

The core coordinator owns mutable order state and a durable
journal.

A valid transition is prepared against candidate state, appended
to the journal, synchronized, and then published.

```mermaid
flowchart LR
    A["Candidate transition"] --> V{"Valid?"}
    V -->|No| R["Reject"]
    V -->|Yes| J["Append journal"]
    J --> S["Synchronize"]
    S -->|Success| P["Publish state"]
    S -->|Failure| B["Block writer and recover"]
```

Invalid transitions must not be published.

Ambiguous storage failures must block the affected writer.

Recovery reconstructs state without transmitting external
requests.

Local recovery does not eliminate the requirement to reconcile
with the destination.

Durable storage and transport acknowledgments are independent
sources of evidence.

## 8. Authorization and Submission

The execution workflow separates:

1. Strategy proposal.
2. Risk assessment and approval.
3. Exact destination payload.
4. Final venue and portfolio checks.
5. Durable one-send claim.
6. Durable send-start marker.
7. Single transport attempt.
8. Outcome classification and persistence.
9. Monitoring and reconciliation.

An approval must bind the exact economic and destination
instruction and must have a bounded lifetime.

The durable one-send claim must survive process restart and
cannot be deleted to allow another attempt.

An uncertain submission must be reconciled rather than retried.

The local operator approval workflow is not an authenticated
riskrt service decision.

The standalone riskrt integration exercises risk approval
handoff concepts. Complete production authorization, reservation
consumption and terminal risk feedback remain integration goals.

## 9. Coinbase Execution

The Coinbase adapter remains the first production execution
destination.

The initial live pilot is supervised, single-order crypto spot.

The supervised path supports a narrowly restricted set of
post-only limit buy instructions.

Product identity, price and quantity increments, portfolio,
permissions, balances, market conditions and preview evidence
must be checked before sending.

### 9.1 Credentials

Read-only and trading credentials have separate permissions.

Trading credentials require View and Trade permissions and must
not have Transfer permission.

Ed25519 authentication must support standalone Coinbase key IDs.

Credentials must remain outside version control and must not be
included in operational evidence.

### 9.2 Submission Outcomes

| Classification | Interpretation |
|---|---|
| Accepted | Matching venue order identity was returned |
| Declined | Explicit venue refusal was observed |
| Uncertain | Acceptance or refusal cannot be established |

An accepted response is not a fill.

An uncertain response is reconciled by client order ID.

An observed outcome is retained independently of a subsequent
failure to save it.

### 9.3 Monitoring and Cancellation

Monitoring is tied to the accepted order's saved claim.

Historical authorization is verified using its original
timestamps rather than requiring a currently valid approval.

Cancellation requires separate supervised authorization and
a durable cancellation intent.

Cancellation targets the saved venue order ID.

No automatic cancellation retry is permitted.

Terminal status must be established by venue observation and
execution reconciliation.

### 9.4 Completion and Admission

Terminal reconciliation independently compares quantity,
execution count, filled value and commissions.

Stable and settled observations are required.

A completion record binds the retained evidence and resulting
checkpoint to the original claim.

Recovery-aware admission must inspect relevant historical
claims and verified completion evidence.

Completion may permit a distinct new client order ID when all
applicable admission conditions pass. It never releases the
original ID for reuse.

Uncertain or damaged evidence blocks admission.

## 10. Planck Paper Execution

Planck is used as a controlled venue for testing the same
execution principles without involving Coinbase.

The initial Planck adapter supports:

- Explicit paper or offline simulation identity.
- Configured numeric symbol mappings.
- Exact instrument metadata and version validation.
- Positive integer quantity and price.
- Day limit orders.
- Checked conversion to Planck wire representations.
- Durable numeric client order ID allocation.
- Session identity and report replay validation.

Market, GTC, post-only, IOC and FOK instructions are not
supported by this initial adapter.

The adapter does not silently replace one instruction with
another.

### 10.1 Wire Protocol

Use the `planck-wire` crate from the Planck repository.

The protocol version used by this integration is version 4.

Order-entry messages use fixed-width binary representations.

The initial encoder produces Planck `NewOrder` messages with
checked conversions to:

- Symbol ID: unsigned 16-bit integer.
- Client order ID: unsigned 64-bit integer.
- Price: signed 32-bit ticks.
- Quantity: unsigned 32-bit lots.

Encoding is not authorization or submission.

### 10.2 Durable Client Order Identifiers

Pauli internal identifiers are strings.

Planck client order identifiers are monotonically increasing
numeric values associated with a client session.

The mapping journal retains:

- Format version.
- Execution scope.
- Configured numeric session client ID.
- Internal client order ID.
- Allocated numeric client order ID.
- Chained record checksums.

The journal uses exclusive cooperative file locking.

Use one authoritative mapping journal for each configured
venue instance and numeric client ID. Different portfolio names
must not be used to create competing journals for the same
Planck session.

A newly created journal is never substituted for missing
historical evidence.

Allocation is synchronized before returning its numeric value.

Recovery rejects inconsistent identities, duplicate mappings,
noncontiguous allocations, invalid checksums, oversized
journals and incomplete records.

A numeric mapping is not a durable execution claim.

The submission orchestrator must separately bind the exact
order, mapping, approval and one-send claim.

### 10.3 Session Recovery

Planck reports have implicit sequence numbers.

The login response describes:

- Session ID.
- Venue epoch.
- First delivered report sequence.
- First new report sequence.
- Venue client order ID high-water mark.

A prior checkpoint must match the execution scope and numeric
session identity.

Recovery must reject:

- Unexpected session identity.
- A venue client order ID beyond durable local allocations.
- Unexpected epoch changes.
- Missing checkpoints for sessions with history.
- Report sequence mismatch.
- Invalid replay boundaries.

A heartbeat is not a numbered execution report.

A report cursor advances only after successful persistence of
that report and its corresponding checkpoint transition.

On persistence failure, the cursor is blocked.

A complete replay is not sufficient authorization to send an
order.

A lower venue client order ID high-water mark is not proof
that a locally allocated order was never transmitted.

### 10.4 Remaining Planck Work

The current Planck modules establish offline foundations.

They do not yet provide:

- TCP connection establishment.
- Heartbeat scheduling.
- Login credential management.
- Order transmission.
- Durable execution report and checkpoint persistence.
- Accepted-order identity mapping to cancellation requests.
- Execution normalization into the Pauli coordinator.
- Recovery-aware admission to paper submission.
- Live or paper transport orchestration.

Report sequence handling must be integrated with actual
durable execution storage before paper order transmission is
enabled.

## 11. Accounting and Risk Feedback

Pauli publishes reconciled execution evidence.

riskrt consumes execution evidence to maintain reservations,
portfolio state, exposure and margin controls.

ferrumdesk consumes verified execution events for accounting,
blotters and operator-facing reporting.

Execution publication must support stable event identifiers
and idempotent downstream consumption.

Acknowledgment by one downstream consumer is not evidence that
every consumer has completed its processing.

Execution accounting, risk updates and order lifecycle state
must retain separately identifiable ownership.

## 12. Multi-Leg Execution

A multi-leg proposal is not an atomic venue transaction.

Pauli must eventually represent:

- Parent intent.
- Approved individual legs.
- Submission progress.
- Partial fills.
- Remaining quantities.
- Temporary unhedged exposure.
- Hedge completion.
- Cancellation and recovery state.

riskrt defines permissible exposure and reservation limits.

Pauli must not invent an unapproved hedge or automatically
increase an order to compensate for an uncertain submission.

Single-leg execution must be reliable before introducing
multi-leg coordination.

## 13. Operational Ownership

Mutable execution state has one owner.

Local file locks are cooperative and require all participating
processes to use the same authoritative storage.

A shared session or portfolio must not have competing active
submitters.

The eventual service should use bounded queues, explicit
backpressure, controlled shutdown and durable recovery before
admitting further execution work.

Faraday will provide reproducible deployment and end-to-end
failure scenarios.

ferrumlog will receive operational events without becoming the
authoritative execution journal.

## 14. Trust Boundaries

| Mechanism | Provides | Does not provide |
|---|---|---|
| Journal checksums | Corruption detection | Cryptographic writer identity |
| Plan digest | Exact payload binding | Operator authentication |
| Operator confirmation | Supervised local authorization | Authenticated riskrt approval |
| Portfolio lock | Cooperative writer exclusion | Global venue exclusion |
| Client ID mapping | Stable destination identifier | Permission to resend |
| Replay cursor | Local sequence continuity | Complete economic reconciliation |

A checksum chain cannot independently detect removal of a
complete final record.

Durable directories must be protected against unauthorized
writes, path substitution and administrative rollback.

Credentials must never appear in logs, test fixtures or source
archives.

## 15. Development Sequence

The next paper execution milestones are:

1. Implement Planck order-entry TCP framing and session I/O.
2. Persist decoded execution reports and their checkpoints.
3. Bind accepted venue order IDs to durable order claims.
4. Normalize acceptance, rejection, fills and cancellation.
5. Exercise a partial fill followed by cancellation.
6. Disconnect, reconnect and recover the resulting execution.
7. Integrate riskrt reservation and terminal feedback.
8. Publish reconciled events to ferrumdesk and ferrumlog.
9. Run deterministic integration scenarios through Faraday.
10. Integrate Dirac proposals.

The supervised Coinbase pilot remains a separate operational
milestone. Paper execution must not implicitly authorize it.

## 16. Related Documentation

- [Quick Start](quick_start.md)
- [Persistence](persistence.md)
- [Operations](operations.md)
- [Testing](testing.md)
- [Roadmap](roadmap.md)
- [Supervised Execution](supervised-execution.md)
