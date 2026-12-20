# Pauli Roadmap

## 1. Purpose

This document records Pauli's implemented capabilities,
limitations, development priorities, and operational milestones.

Pauli is the durable execution gateway connecting strategy
proposals and risk approvals with execution destinations.

## 2. Status Definitions

| Status | Meaning |
|---|---|
| Implemented | Implementation and test coverage exist |
| Offline validated | Exercised using synthetic data or local fixtures |
| Unexercised | Implemented but not exercised against the intended venue |
| Planned | Not yet implemented |

Offline validation is not equivalent to live trading readiness.

## 3. Core Execution Capabilities

| Capability | Status |
|---|---|
| Exact quantities and prices | Implemented |
| Order lifecycle and execution deduplication | Implemented |
| Durable journal and deterministic recovery | Implemented |
| Instrument metadata validation | Implemented |
| Execution scope and venue identity | Implemented |
| Intent fingerprints and approvals | Implemented |
| Durable one-send claims | Implemented |
| Uncertain submission recovery | Implemented |
| Supervised cancellation | Implemented |
| Terminal execution reconciliation | Implemented |
| Durable completion evidence | Implemented |
| Recovery-aware admission | Implemented |

The execution lifecycle must remain independent of strategy,
valuation, and authoritative portfolio accounting.

## 4. Coinbase Destination

### 4.1 Existing Capabilities

- Ed25519 authentication.
- Public product and top-of-book observations.
- Authenticated account and historical order reads.
- Exact order preparation and venue previews.
- Separate read-only and trading credentials.
- Supervised, feature-gated order submission.
- Portfolio locking.
- Durable submission claims.
- Accepted, declined and uncertain outcome classification.
- Targeted order monitoring.
- Supervised cancellation.
- Terminal fill and commission reconciliation.
- Recovery-aware portfolio admission.

The production submission path has not yet been exercised
by a completed real-money pilot.

### 4.2 First Live Pilot

The initial pilot remains a narrowly scoped single spot order.

Pilot preparation must independently confirm:

- Newly issued credentials and appropriate account permissions.
- No Transfer permission.
- Matching read-only and trading portfolio scopes.
- Available balance and adequate fee allowance.
- Product trading status and exact instrument increments.
- Passing local preflight.
- Passing Coinbase preview.
- No unresolved historical execution claims.
- Exact, expiring operator approval.

The proposed pilot limit-price notional is up to 25 USD,
subject to the implemented safeguards and venue requirements.

The intended product must be chosen explicitly by the operator
when preparing the actual order.

The pilot must not be submitted automatically as part of
development, integration tests, or restart recovery.

Successful submission must be followed by observation,
reconciliation and durable completion evidence.

### 4.3 Coinbase Pilot Completion Criteria

- Exactly one authorized submission attempt.
- Durable submission claim and send-start evidence.
- Correct venue order identity.
- Preserved submission outcome.
- Observed and reconciled execution status.
- Verified terminal checkpoint when the order becomes terminal.
- No duplicate submission following restart.
- No unrelated external account activity initiated by Pauli.

A resting limit order may remain open or receive no fill.

Cancellation, if needed, is a separately authorized operation.

## 5. Planck Paper Destination

Planck provides a controlled execution destination for testing
failure handling, recovery, partial fills and cancellation.

### 5.1 Adapter Foundations

The initial adapter uses the authoritative `planck-wire` crate
from the Planck repository.

Capabilities established by the first adapter batch:

- Paper and offline execution scope isolation.
- Configured numeric symbol mappings.
- Exact instrument units and metadata versions.
- Checked quantity and price conversion.
- Day limit order encoding.
- Durable numeric client order ID allocation.
- Session identity validation.
- Replay gap and epoch-change detection.
- Report cursor advancement after successful persistence.

The Planck adapter does not enable the Coinbase live-trading
feature.

### 5.2 Session and Report Infrastructure

The second adapter batch adds:

- Bounded binary TCP framing.
- Complete venue message decoding.
- Append-only execution report storage.
- Chained SHA-256 record checksums.
- Exclusive cooperative writer ownership.
- Recovery of the next report sequence.
- Explicit loopback TCP login.
- Heartbeat transmission.
- Report observation and durable persistence.
- Session closure after malformed input or persistence failure.
- Mock venue integration tests.
- Offline report recovery demonstration.

These modules preserve raw venue observations.

They do not yet reconcile those observations against approved
order quantities, accepted venue order identities, or economic
portfolio state.

### 5.3 Next Planck Milestones

1. Normalize accepted and rejected order reports.
2. Maintain durable internal-to-venue order identity bindings.
3. Normalize executions and verify remaining quantities.
4. Verify cancellation quantities and terminal state.
5. Bind report processing to the core order coordinator.
6. Persist paper execution claims before transmission.
7. Implement supervised paper order submission.
8. Implement supervised paper cancellation.
9. Exercise partial-fill and cancellation races.
10. Validate deterministic restart and reconnect recovery.

No order submission or cancellation transmission is exposed
by the current Planck TCP session interface.

### 5.4 End-to-End Paper Acceptance Scenario

The target integration scenario is:

1. Create and approve an order for ten lots.
2. Allocate its durable numeric client order ID.
3. Persist the one-send claim.
4. Submit one Planck limit order.
5. Observe acceptance.
6. Execute four lots.
7. Request cancellation of the remaining six lots.
8. Observe confirmed cancellation.
9. Reconcile all execution reports.
10. Restart the execution gateway.
11. Reconstruct the same economic and terminal order state.

The final recovered result must contain:

- Original quantity: ten lots.
- Executed quantity: four lots.
- Cancelled quantity: six lots.
- Open quantity: zero.
- No duplicate executions.
- No duplicate submission.

The current report recovery demonstration tests the observation
and persistence subset of this scenario using fictional reports.

## 6. riskrt Integration

riskrt owns portfolio risk state, pre-trade limits, reservations,
approval decisions, exposure and future margin requirements.

Pauli owns execution admission and execution state.

The standalone integration under `integrations/riskrt` provides
a foundation for approval handoff.

Remaining integration work includes:

- Production authorization contract.
- Durable binding of approval to execution scope.
- Reservation consumption.
- Reservation retention while execution is uncertain.
- Terminal execution feedback.
- Idempotent downstream application.
- Restart reconciliation across both systems.

Local operator approval must not be represented as authenticated
riskrt authorization.

## 7. Downstream Execution Consumers

### 7.1 ferrumdesk

ferrumdesk will consume verified execution events for:

- Execution accounting.
- Trade blotters.
- Position and cash reporting.
- Commission reporting.
- Operator investigation.

Pauli must retain stable execution identifiers so that repeated
delivery does not duplicate accounting entries.

### 7.2 ferrumlog

ferrumlog will aggregate:

- Execution lifecycle events.
- Submission decisions.
- Recovery and reconciliation events.
- Operational failures.
- Audit and diagnostic information.

The centralized logging system is not a replacement for Pauli's
authoritative local execution journal.

### 7.3 Dirac

Dirac will produce versioned strategy proposals.

It must not bypass riskrt or submit directly to Coinbase.

Pauli must execute only instructions that have passed the
applicable authorization and destination checks.

### 7.4 Maxwell

Maxwell will supply market-state observations for:

- Pre-trade checks.
- Price collars.
- Market data freshness.
- Execution context.
- Paper venue integration.

Market data observation is not proof that a particular order
was accepted or executed.

## 8. Multi-Leg Execution

Future relative-value strategies will require support for:

- Spot and derivative exposure.
- Parent and child execution intentions.
- Independent destination orders.
- Temporary unhedged exposure.
- Partial fills and rejected legs.
- Relative execution progress.
- Approved hedge completion.
- Collateral and margin considerations.

Multi-leg execution is not inherently atomic.

An uncertain leg must be reconciled before compensating
instructions can be authorized.

Hedge quantities must remain within explicit risk approval.

## 9. Infrastructure and Deployment

Faraday will provide reproducible integration and deployment
infrastructure.

Target scenarios include:

- Local Planck and Pauli integration.
- Maxwell market data integration.
- Controlled process termination.
- Recovery after network disconnection.
- Durable artifact collection.
- Downstream execution replay.
- Duplicate delivery and idempotency tests.
- Isolated paper and live environments.

Live credentials must remain outside packaged source,
container images, and test artifacts.

## 10. Known Limitations

### 10.1 Execution

- Supervised single-order execution remains the initial focus.
- No autonomous strategy execution.
- No complete multi-leg execution coordinator.
- No production derivative execution adapter.
- No automatic submission retry after uncertainty.

### 10.2 Planck Transport

- Loopback TCP only.
- No production endpoint authentication.
- No automatic heartbeat scheduler.
- No automatic reconnection.
- No order transmission in the current TCP interface.
- No automatic recovery across venue epoch changes.
- No automatic recovery of missing report history.

A blocking socket timeout applies to individual socket
operations rather than a strict total message deadline.

### 10.3 Persistence

- Bounded journals.
- No automatic rotation or compaction.
- No automatic truncation repair.
- Cooperative file locking.
- Directory-entry synchronization intended for Unix.
- One authoritative journal location per execution identity.
- Checksums are not cryptographic writer authentication.
- Complete final-record deletion cannot be independently
  detected without external evidence.

### 10.4 Accounting

- Authoritative portfolio state is external to Pauli.
- Full cross-system accounting reconciliation is not complete.
- Fee handling must preserve exact venue evidence.
- Downstream consumer acknowledgments require explicit tracking.

## 11. Validation

Standard workspace validation:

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

Planck-specific validation:

    cargo test --offline \
        -p pauli-planck \
        --locked

    cargo run --offline \
        -p pauli-planck \
        --example report_recovery \
        --locked

Coinbase feature validation must remain part of regression tests.

Compiling with the live-trading feature does not authorize
submission.

## 12. Related Documentation

- [Architecture](architecture.md)
- [Persistence](persistence.md)
- [Operations](operations.md)
- [Testing](testing.md)
- [Supervised Execution](supervised-execution.md)
