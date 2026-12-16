# Pauli architecture

## Goal

Pauli turns approved trading intentions into durable, tracked
destination orders and normalized execution events.

The initial external destination is Coinbase Advanced Trade.
The initial execution scope is supervised crypto spot trading.

Future scope includes crypto derivatives and coordinated multi-leg
execution.

## Design principles

- Exact fixed-point arithmetic for execution quantities and prices.
- Explicit order lifecycle transitions.
- Durable intent before external side effects.
- Stable client and destination order identifiers.
- Conservative treatment of uncertain submission outcomes.
- Execution deduplication.
- Deterministic replay.
- Explicit ownership of mutable execution state.
- Bounded data collection.
- Conservative portfolio admission.
- Separation of execution, strategy, valuation and risk.

## Workspace architecture

```mermaid
flowchart TD
    Submit["pauli-submit"]
    Intent["pauli-intent"]
    Coinbase["pauli-coinbase"]
    Recovery["pauli-recovery"]
    Reconcile["pauli-reconcile"]
    Core["pauli-core"]

    Submit --> Intent
    Submit --> Coinbase
    Submit --> Recovery
    Submit --> Reconcile
    Submit --> Core

    Intent --> Coinbase
    Intent --> Core

    Recovery --> Reconcile
    Recovery --> Core

    Reconcile --> Core
```

### pauli-core

Destination-independent execution primitives:

- Client order identifiers.
- Canonical instrument identifiers.
- Quantities and prices.
- Order instructions.
- Normalized executions.
- Order lifecycle state.
- Execution deduplication.
- Bounded order manager.
- Journal record encoding.
- Disk journaling.
- Coordinated persistence and state changes.
- Deterministic replay.

The core does not authenticate with or submit orders to Coinbase.

### pauli-coinbase

Coinbase-specific integration:

- Public product metadata.
- Top-of-book observations.
- Ed25519 authentication.
- Account observations.
- Permission and portfolio observations.
- Order history.
- Fill history.
- Targeted historical order observations.
- Client-order-ID search.
- Venue submission response classification.

Destination-specific JSON remains separate from normalized execution
state.

### pauli-reconcile

Normalization and reconciliation:

- Conversion of execution quantities into lots.
- Conversion of execution prices into ticks.
- Validation of instrument increments.
- Deduplication of execution identifiers.
- Lifecycle preview using normalized executions.
- Comparison of cumulative local and venue execution quantities.

Reconciliation must not silently alter a conflicting execution.

### pauli-recovery

Durable recovery checkpoints:

- Recovery input retention.
- Source execution evidence.
- Reconstructed execution journals.
- Checkpoint integrity metadata.
- Recovery and verification.
- Comparison between reconstructed state and retained evidence.

Recovery must not transmit an order.

### pauli-intent

Execution preparation:

- Trading proposal and approval identifiers.
- Destination and instrument mapping.
- Exact decimal arithmetic.
- Spot order payload construction.
- Product constraint validation.
- Balance and permission validation.
- Local market preflight.
- Coinbase venue previews.
- Preview evidence retention.

The current intent model is not an authenticated riskrt approval
contract.

### pauli-submit

Supervised execution orchestration:

- Expiring execution plans.
- Digest-bound operator approval.
- Portfolio locks.
- Durable one-send claims.
- Send-start markers.
- Final submission checks.
- Transport classification.
- Outcome persistence.
- Historical accepted-order inspection.
- Targeted order monitoring.
- Durable cancellation intent.
- Single-order cancellation.
- Durable terminal venue evidence.
- Execution and fee reconciliation.
- Terminal checkpoint publication and recovery.

Live destination operations require the live-trading feature.

## Responsibility boundaries

### Dirac

Owns strategy selection and construction of trading proposals.

Future proposals may include:

- Relative-value opportunities.
- Spot and derivative basis trades.
- Carry strategies.
- Multi-instrument hedge requirements.
- Execution urgency and strategy constraints.

Dirac does not own venue order state.

### ferrumquant and cuPricer

Own quantitative analytics:

- Fair-value calculations.
- Pricing models.
- Hedge ratios.
- Sensitivities.
- Scenario valuation.
- CPU and GPU quantitative calculations.

Analytics may inform Dirac and riskrt.

They do not authorize destination orders directly.

### riskrt

Owns portfolio risk decisions:

- Pre-trade approval.
- Exposure and concentration limits.
- Margin and collateral constraints.
- Temporary unhedged exposure.
- Portfolio stress scenarios.
- Approved execution quantities.

The authenticated riskrt-to-Pauli contract remains to be implemented.

### Pauli

Owns external execution:

- Destination preparation.
- Durable execution authorization records.
- Order submission and cancellation.
- Order observations.
- Venue execution reconciliation.
- Restart recovery.
- Execution outcome evidence.

Pauli must not independently invent strategy decisions or increase
approved trading quantities.

### ferrumdesk

Intended owner of execution accounting and position representation:

- Trade records.
- Positions.
- Cash movements.
- Fees.
- Realized and unrealized P&L.
- Operator execution visibility.

The current terminal checkpoint does not post accounting entries
to ferrumdesk.

### Other infrastructure

- Planck provides a controlled matching destination.
- Maxwell provides market data.
- ferrumlog provides centralized logging and audit infrastructure.
- Faraday provides deployment and integration testing infrastructure.

## Submission lifecycle

```mermaid
flowchart TD
    A["Passing preview evidence"] --> B["Expiring execution plan"]
    B --> C["Operator confirmation"]
    C --> D["Portfolio ownership"]
    D --> E["Durable one-send claim"]
    E --> F["Final checks"]
    F --> G["Durable send-start marker"]
    G --> H["Single transport attempt"]

    H --> I["Accepted"]
    H --> J["Declined"]
    H --> K["Uncertain"]

    I --> L["Persist outcome"]
    J --> L
    K --> L

    I --> M["Monitor accepted order"]
    K --> N["Reconcile by client order ID"]
    J --> O["Conservative review"]
```

The external request is never automatically retried.

An existing claim must not be removed merely to allow another
submission attempt.

An outcome persistence failure does not erase an observed
destination response from the returned execution receipt.

## Ownership model

Portfolio locking coordinates cooperating Pauli processes.

All cooperating submission and cancellation processes must use the
same durable lock and claim directories.

A portfolio lease is held through submission or cancellation
outcome persistence.

The lock does not coordinate independent applications, manual
Coinbase activity or processes using unrelated lock directories.

The current pilot admission policy is deliberately conservative.

A verified terminal recovery checkpoint does not yet release
the next-order gate.

## Monitoring and cancellation

Monitoring is bound to the original accepted claim.

The historical approval is validated against its claim and
send-start timestamps rather than its current expiry.

The order observation must agree with:

- Authenticated portfolio.
- Original client order ID.
- Accepted venue order ID.
- Product.
- Order side.
- Product type.
- Quantity units.
- Approved limit order configuration.

Cancellation is separately supervised.

The cancellation request must target exactly one saved venue
order ID.

The cancellation intent is persisted before transmission.

An acknowledged cancellation request is not a confirmed
cancelled order.

Fills may occur before, during or after a cancellation request.

The monitor reports cumulative venue evidence; it is not a
background event processor.

## Terminal reconciliation

Terminal reconciliation uses a bracketed observation:

```mermaid
flowchart TD
    A["Load original accepted claim"] --> B["Authenticate View-only session"]
    B --> C["First order observation"]
    C --> D["Collect bounded fill pages"]
    D --> E["Second order observation"]
    E --> F["Retain checksummed venue evidence"]
    F --> G["Normalize and deduplicate executions"]
    G --> H["Compare quantities, counts, values and fees"]
    H --> I{"Stable, settled and consistent?"}
    I -->|Yes| J["Publish terminal checkpoint"]
    I -->|No| K["Retain evidence for review"]
    J --> L["Recover and independently verify"]
```

The observations are not an atomic venue snapshot.

Consistency between the first and second observations increases
confidence in the captured execution evidence but does not prove
that the venue history is immutable.

The audit compares:

- Reported cumulative filled quantity.
- Normalized individual execution quantities.
- Unique execution count.
- Reported number of fills.
- Reported executed value.
- Exact reconstructed execution value.
- Reported commissions.
- Reported total fees.

Missing fields, unsupported precision, conflicting duplicates
and incompatible instrument increments require investigation.

The terminal checkpoint is a reconstructed execution lifecycle,
not a chronological recording of every original venue event.

It is separate from any existing running execution journal.

## Durable storage model

```mermaid
flowchart TD
    Plan["Approved plan"] --> Claim["Attempt record"]
    Claim --> Started["Send-start marker"]
    Started --> Outcome["Submission outcome"]

    Outcome --> Observation["Accepted order observation"]
    Observation --> CancelIntent["Cancellation intent"]
    CancelIntent --> CancelOutcome["Cancellation outcome"]

    Observation --> Evidence["Venue evidence file"]
    CancelOutcome --> Observation

    Evidence --> Input["Normalized checkpoint input"]
    Input --> Journal["Reconstructed journal"]
    Journal --> Seal["Checkpoint integrity seal"]
    Seal --> Terminal["Terminal report"]
```

Original attempt records remain retained.

New evidence and checkpoint files use create-new semantics
where applicable, rather than silently replacing prior evidence.

Checksums detect unintended modification and corruption.
They are not authentication against an actor who can replace
both a file and its checksum.

## Replay contract

Replay begins at sequence one and requires contiguous journal
records.

A sequence gap, repeated record sequence, unknown order or
invalid lifecycle transition fails reconstruction.

Recovery constructs fresh state.

A failed recovery must not replace verified existing state.

Repeated execution delivery is valid only when the execution
identifier and normalized payload agree.

Replay performs no destination requests.

## Instrument contract

Each instrument definition provides:

- Canonical internal identifier.
- Destination symbol.
- Exact quantity increment.
- Exact price increment.
- Minimum order quantity in internal lots.

Venue preflight additionally considers applicable product
restrictions and order constraints.

Instrument metadata can change over time.

The current terminal reconstruction requires trusted historical
quantity and price increments supplied explicitly.

A future approved plan must retain these historical units
directly so that recovery does not depend on current venue
metadata.

## Future multi-leg execution

A multi-leg proposal is not equivalent to an atomic venue order.

Pauli must explicitly represent:

- Proposal identity.
- Individual leg identity.
- Approved leg quantities.
- Submitted quantities.
- Executed quantities.
- Remaining quantities.
- Temporary unhedged exposure.
- Hedge completion obligations.
- Cancellation state.
- Recovery state.

Execution of one leg can create material exposure before another
leg completes.

Future riskrt integration must authorize temporary exposure limits
and permissible hedge actions.

Pauli must not infer that all legs executed successfully merely
because a submission was accepted.

The sequential single-order workflow is the foundation for the
future multi-leg coordinator.

## Future completion and accounting

A terminal checkpoint alone does not establish that the execution
obligation has been completely discharged.

Future completion records must bind:

- Original claim identity.
- Venue order identity.
- Terminal evidence digest.
- Verified recovery checkpoint.
- Historical instrument metadata.
- Accounting or downstream delivery state.
- Explicit completion policy.

Completion must preserve the full execution and audit history.

The next-order admission policy must consider unresolved prior
attempts and outstanding execution obligations.

A permanently retained completion record is preferable to
deleting previous claims.

## Service architecture direction

The initial execution service should favor predictable ownership
and recoverability over unnecessary concurrency.

The intended concurrency model includes:

- A single owner of mutable execution state.
- Bounded command queues.
- Bounded observation queues.
- Independent venue I/O tasks.
- Explicit backpressure.
- Controlled shutdown.
- Durable recovery before accepting new execution work.

The current blocking HTTP adapters and supervised examples are
not yet a continuously running execution service.

Future optimization should preserve the execution invariants
before introducing asynchronous or lower-latency paths.

## Operational reference

See [Supervised execution](supervised-execution.md) for:

- Credential requirements.
- Permission checks.
- Operator approval.
- Submission safety.
- Monitoring.
- Cancellation.
- Terminal reconciliation.
- Validation commands.

Live execution procedures belong in that guide rather than
being duplicated throughout the documentation.
