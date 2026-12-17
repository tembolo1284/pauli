# Pauli Architecture

## 1. Introduction

Pauli is the execution gateway of the trading ecosystem.

It accepts an approved trading intention, submits exactly one
destination order for it, follows that order to a terminal
state, and produces a verified record of what executed.

The initial destination is Coinbase Advanced Trade.
The initial scope is supervised, single-order crypto spot.

Pauli is currently a set of libraries driven by examples.
It is not yet a continuously running service.

## 2. System Context

```mermaid
flowchart LR
    DIRAC["Dirac"] -.-> RISK["riskrt"]
    QUANT["ferrumquant / cuPricer"] -.-> DIRAC
    QUANT -.-> RISK

    RISK -.-> PAULI["Pauli"]
    MAXWELL["Maxwell"] -.-> PAULI

    PAULI --> COINBASE["Coinbase Advanced Trade"]
    PAULI -.-> PLANCK["Planck"]

    PAULI -.-> DESK["ferrumdesk"]
    PAULI -.-> LOG["ferrumlog"]
```

Solid lines are implemented. Dotted lines are planned.

### 2.1 Pauli Responsibilities

- Destination preparation and constraint validation.
- Stable client and venue order identifiers.
- Durable intent before external side effects.
- Order submission and cancellation.
- Order observation.
- Execution normalization and reconciliation.
- Restart recovery.
- Retained evidence of every outcome.

### 2.2 Non-Responsibilities

| Concern | Owner |
|---------|-------|
| Strategy selection and trade proposals | Dirac |
| Valuation, sensitivities, hedge ratios | ferrumquant, cuPricer |
| Pre-trade approval and exposure limits | riskrt |
| Market data | Maxwell |
| Positions, cash, fees, and P&L | ferrumdesk |
| Centralized audit logging | ferrumlog |
| Deployment and integration testing | Faraday |

Pauli must not invent strategy decisions or increase an
approved quantity.

## 3. Workspace Layers

```mermaid
flowchart TD
    SUBMIT["pauli-submit"]
    INTENT["pauli-intent"]
    RECOVERY["pauli-recovery"]
    RECONCILE["pauli-reconcile"]
    COINBASE["pauli-coinbase"]
    CORE["pauli-core"]

    SUBMIT --> INTENT
    SUBMIT --> RECOVERY
    SUBMIT --> RECONCILE
    SUBMIT --> COINBASE
    SUBMIT --> CORE

    INTENT --> COINBASE
    INTENT --> CORE

    RECOVERY --> RECONCILE
    RECOVERY --> COINBASE
    RECOVERY --> CORE

    RECONCILE --> COINBASE
    RECONCILE --> CORE

    COINBASE --> CORE
```

| Crate | Owns | Key types |
|-------|------|-----------|
| `pauli-core` | Destination-independent order state | `NewOrder`, `TrackedOrder`, `OrderManager`, `Coordinator`, `JournalWriter` |
| `pauli-coinbase` | Everything Coinbase-shaped | `PublicClient`, `ReadOnlyClient`, `SubmissionOutcome`, `History` |
| `pauli-reconcile` | Venue fills to internal executions | `ExecutionPlan`, `CumulativeAssessment` |
| `pauli-recovery` | Immutable checkpoints | `RecoveryInput`, `RecoveryCheckpoint` |
| `pauli-intent` | What is to be traded and whether it may be | `OrderIntent`, `RiskApproval`, `ExactDecimal`, `PreflightDecision` |
| `pauli-submit` | The supervised workflow | `PlanDraft`, `ApprovedPlan`, `SendPermit`, `AcceptedClaim`, `VenueEvidence` |

### 3.1 Layering Rules

`pauli-core` performs no network operations and knows nothing
about Coinbase.

`pauli-coinbase` exposes reads and order preview only. Its
account, snapshot, and preview calls reject a key that has
Trade or Transfer permission.

Order creation and cancellation exist in exactly one place:
the private `trading` module of `pauli-submit`, compiled only
with the `live-trading` feature.

## 4. Numeric Model

Quantity is an integer count of lots. Price is an integer
count of ticks. Both must be positive.

`InstrumentSpec` supplies the exact decimal size of one lot
and one tick, with at most 18 decimal places.

| Field | Example |
|-------|---------|
| Instrument | `CRYPTO:SPOT:BTC:USD` |
| Destination symbol | `BTC-USD` |
| Quantity increment | 0.00000001 BTC |
| Price increment | 0.01 USD |
| 1000 lots | 0.00001000 BTC |
| 9000000 ticks | 90000.00 USD |

Wire decimals are converted with `ExactDecimal`, which uses
checked integer arithmetic.

Signs, scientific notation, fractional lots, fractional ticks,
and overflow are rejected. Nothing is rounded silently.

Venue amounts that Pauli does not normalize, such as
commissions, remain strings.

## 5. Order Lifecycle

```mermaid
stateDiagram-v2
    [*] --> Created
    Created --> PendingSubmit: submission_started
    PendingSubmit --> SubmissionUnknown: submission_uncertain
    PendingSubmit --> Working: acknowledged
    SubmissionUnknown --> Working: acknowledged
    PendingSubmit --> Rejected: rejected
    SubmissionUnknown --> Rejected: rejected

    Working --> PartiallyFilled: execution
    PartiallyFilled --> Filled: execution
    Working --> Filled: execution

    Working --> PendingCancel: cancel_requested
    PartiallyFilled --> PendingCancel: cancel_requested
    PendingCancel --> Working: cancel_rejected
    PendingCancel --> PartiallyFilled: cancel_rejected
    PendingCancel --> Cancelled: cancel_confirmed
    Working --> Cancelled: cancel_confirmed
    PartiallyFilled --> Cancelled: cancel_confirmed

    Filled --> [*]
    Cancelled --> [*]
    Rejected --> [*]
```

The diagram omits some edges for readability. The rules below
are complete.

### 5.1 Submission

Registration creates an order in `Created`. It does not submit
anything.

A timeout after the request was sent becomes
`SubmissionUnknown`. The destination may have accepted it.

An unresolved submission is never resent and never receives a
fresh client order ID. It is resolved by evidence: an
acknowledgment, a rejection, a cancellation, or an execution.

### 5.2 Executions

Fill quantity is incremental.

An execution is accepted in every status except `Created`,
`Rejected`, and `Filled`. It can therefore resolve an uncertain
submission before any acknowledgment arrives.

| Case | Result |
|------|--------|
| Same execution ID, same payload | `Duplicate`, state unchanged |
| Same execution ID, different payload | Error |
| Quantity exceeds the unfilled remainder | Error |
| Execution for a different order | Error |
| Total reaches the order quantity | `Filled` |

An error leaves the order unchanged.

### 5.3 Cancellation

`cancel_requested` records intent only.

`cancel_confirmed` closes the unfilled remainder. It is also
accepted without a prior request, which covers venue-initiated
cancellation and expiry.

A fill that arrives after confirmation is still applied. A
cancelled order can have a nonzero filled quantity, and a late
fill that completes the order moves it to `Filled`.

A cancellation confirmation that arrives after a complete fill
is a duplicate. The order stays `Filled`.

### 5.4 Retention

`OrderManager` has a fixed capacity and retains completed
orders so that a client order ID can never be reused.

Reaching capacity rejects further registration.

## 6. Durable State

`Coordinator` owns an `OrderManager` and an exclusively locked
journal. Every change follows the same three steps.

```mermaid
flowchart LR
    CMD["Register or Event"] --> CAND["Apply to Candidate Copy"]
    CAND -->|"Invalid"| REJECT["Reject, Nothing Written"]
    CAND -->|"Valid"| JOURNAL["Append and Sync"]
    JOURNAL -->|"I/O Error"| BLOCK["Coordinator Blocked"]
    JOURNAL -->|"Synced"| PUBLISH["Publish Candidate"]
```

An invalid change is never journaled.

A change is visible in memory only after its record has been
synchronized.

A write or synchronization error blocks the coordinator
permanently, because the on-disk result is ambiguous.

### 6.1 Replay Contract

Replay starts at sequence 1 and requires contiguous records.

A sequence gap, a repeated sequence, an event for an unknown
order, or an invalid transition fails reconstruction.

Replay builds fresh state and performs no destination
requests. Recovered local state still needs destination
reconciliation before trading can resume.

File formats are specified in [Persistence](persistence.md).

## 7. Execution Preparation

`pauli-intent` turns a proposal into an exact Coinbase payload
and the evidence that it was checked.

```mermaid
flowchart TD
    INTENT["OrderIntent"] --> FP["SHA-256 Fingerprint"]
    FP --> APPROVAL["RiskApproval Bound to Fingerprint"]
    APPROVAL --> PREPARE["Prepare Exact Payload"]
    SNAP["Product, Permission, Balance Snapshots"] --> PREFLIGHT["Local Preflight"]
    PREPARE --> PREFLIGHT
    BOOK["Top of Book"] --> PASSIVE["Passive Price Check"]
    PREFLIGHT --> PREVIEW["Coinbase Order Preview"]
    PASSIVE --> PREVIEW
    PREVIEW --> EVIDENCE["Preview Evidence File"]
```

The fingerprint binds proposal, leg, portfolio, destination,
order fields, numeric units, and post-only behavior. Changing
any of them invalidates the approval.

Preflight checks approval expiry, quantity and notional caps,
snapshot freshness, product identity and increments, product
restrictions, portfolio scope, and available quote balance
plus a configured fee buffer.

An insufficient balance is returned as a structured rejection
with required and available amounts. Every other failure is an
error.

The only supported instruction is a base-sized limit order
that is good-till-cancelled.

## 8. Supervised Submission

```mermaid
flowchart TD
    A["Passing Preview Evidence"] --> B["Expiring Plan"]
    B --> C["Operator Types Confirmation"]
    C --> D["Portfolio Lease"]
    D --> E["Final Checks"]
    E --> F["Durable One-Send Claim"]
    F --> G["Final Checks"]
    G --> H["Durable Send-Start Marker"]
    H --> H2["Final Checks"]
    H2 --> I["Single Transport Attempt"]

    I --> J["Accepted"]
    I --> K["Declined"]
    I --> L["Uncertain"]

    J --> M["Persist Outcome"]
    K --> M
    L --> M
```

### 8.1 Plan and Approval

A plan is derived from a preview evidence file and carries a
SHA-256 digest over its entire content.

| Limit | Value |
|-------|-------|
| Maximum evidence age at planning | 60 seconds |
| Maximum plan lifetime | 30 seconds |
| Supported products | BTC-USD, ETH-USD, SOL-USD |
| Side | Buy, post-only |
| Limit-price notional | 1 to 25 USD |

The operator approves by typing `APPROVE ONE ORDER` followed
by the plan digest. A plan has a mode, `OfflineOnly` or
`SupervisedLive`, and an offline plan cannot reach the live
entry point.

Version 2 plans bind the instrument's increments and minimum
lot count into the digest. Reconciliation later uses those
historical units and never depends on current venue metadata.

### 8.2 Claim and Send

The claim file name is a hash of destination, portfolio, and
client order ID. It is created with create-new semantics, so a
second claim for the same client order ID fails, even with a
different plan.

Claims are never removed automatically.

The send-start marker is synchronized before the transport is
invoked. If it cannot be written, nothing is sent.

Final checks run three times: before the claim, before the
marker, and again after the marker. A failure at any point is
recorded as a not-sent outcome.

The transport makes one attempt. Redirects and retries are
disabled.

### 8.3 Outcomes

| Outcome | Meaning | Next action |
|---------|---------|-------------|
| Accepted | Venue returned a matching order ID | Monitor the order |
| Declined | Venue explicitly refused the request | Review |
| Uncertain | Timeout, malformed, mismatched, or duplicate reply | Reconcile by client order ID |

The classified response and the result of persisting it are
returned separately. A storage failure never erases an observed
venue response.

### 8.4 Admission

Before sending, the live path refuses to proceed if the venue
reports any open order, or if another attempt for the same
portfolio exists in the claim directory in any state other
than a clean recorded no-send.

A verified completion record does not yet release this gate.

## 9. Monitoring and Cancellation

Monitoring loads the original accepted claim and requests that
one order by its saved venue order ID, using the View-only key.

The historical approval is validated at its claim and
send-start timestamps, not against the current time.

Portfolio, order ID, client order ID, product, side, product
type, size units, and limit configuration must all match.
Missing fields fail closed. An unfamiliar status is unresolved.

Each call is a single observation. There is no background
poller.

Cancellation is separately supervised:

| Limit | Value |
|-------|-------|
| Confirmation text | `CANCEL ONE ORDER` plus venue order ID and plan digest |
| Authorization lifetime | 60 seconds |
| Maximum age of the pre-send observation | 15 seconds |
| Requests per accepted claim | One |

A cancellation intent is persisted before the request is sent.
Once it exists, no further cancellation request is permitted
for that claim, even if the process died before sending.

An acknowledgment is not a terminal status. Fills can race
with cancellation.

## 10. Terminal Reconciliation and Completion

```mermaid
flowchart TD
    A["Load Accepted Claim"] --> B["First Order Read"]
    B --> C["Bounded Fill Pages"]
    C --> D["Second Order Read"]
    D --> E["Checksummed Venue Evidence"]
    E --> F["Normalize and Deduplicate"]
    F --> G["Compare Quantity, Count, Value, Fees"]
    G --> H{"Stable, Settled, Consistent?"}
    H -->|"Yes"| I["Publish Terminal Checkpoint"]
    H -->|"No"| J["Keep Evidence for Review"]
    I --> K["Record Completion"]
```

The two order reads bracket the fill scan. Agreement between
them is evidence of consistency, not an atomic snapshot.

The audit compares four things independently:

- Sum of normalized lots against reported filled size.
- Unique execution count against reported number of fills.
- Sum of size times price against reported filled value.
- Sum of commissions against reported total fees.

There is no rounding tolerance.

Only a stable, settled `FILLED`, `CANCELLED`, or `EXPIRED`
order with every check consistent can publish a terminal
checkpoint. `FAILED` requires manual review.

A completion record then binds the claim, the historical
units, the checkpoint, and any cancellation records together.

Completion proves supported execution reconciliation. It does
not post to ferrumdesk, release the client order ID claim, or
authorize another order.

## 11. Ownership and Concurrency

Mutable order state has one owner. `OrderManager` and
`Coordinator` are not shared across threads.

A journal has one writer, enforced by an exclusive advisory
file lock. Readers take a shared lock and fail immediately if
a writer is active.

A portfolio has one active submitter, enforced by a lock file
in a shared lock directory. The lease is held through outcome
persistence for submission, cancellation, and completion.

Locks are cooperative. They do not coordinate other
applications, manual Coinbase activity, or Pauli processes
pointed at a different lock directory.

HTTP is blocking, with a 5 second connect timeout and a
15 second request timeout.

## 12. Trust Boundaries

| Mechanism | Detects | Does not provide |
|-----------|---------|------------------|
| CRC-32 journal frames | Accidental corruption | Authentication |
| SHA-256 file and plan digests | Modification | Protection from a writer who replaces file and digest |
| Operator confirmation | An unintended or altered plan | Cryptographic identity |
| `RiskApproval` | A changed intent | An authenticated riskrt decision |
| Portfolio lock | A second cooperating submitter | Exclusion of other software |

Credentials are read from an explicitly selected dotenv file.
Process environment variables are not modified. Secrets are
zeroized in memory and excluded from errors and debug output.

## 13. Architectural Invariants

- Intent is durable before any external side effect.
- One client order ID produces at most one submission attempt.
- An uncertain submission is never automatically resent.
- Acceptance is not execution.
- A cancellation acknowledgment is not cancellation.
- A repeated execution is counted once.
- A conflicting execution is an error, never an overwrite.
- An observed venue response survives a persistence failure.
- Existing evidence is never overwritten or deleted.
- Inconsistent identity or evidence fails closed.
- No floating-point value represents a quantity or a price.

## 14. Related Documentation

- [Quick Start](quick_start.md)
- [Persistence](persistence.md)
- [Operations](operations.md)
- [Testing](testing.md)
- [Roadmap](roadmap.md)
