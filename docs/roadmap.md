# Pauli Roadmap

## 1. Purpose

Pauli is the durable execution gateway of the trading ecosystem.

It owns order execution, submission evidence, lifecycle state,
venue reconciliation, and deterministic recovery.

It does not own strategy selection, valuation, or the
authoritative portfolio risk ledger.

## 2. Execution Destinations

| Destination | Purpose | Status |
|---|---|---|
| Coinbase | Supervised real-money crypto spot execution | Implemented; live pilot pending |
| Planck | Controlled paper execution and recovery testing | Connectivity and reconciliation foundations |
| Derivatives venues | Future relative-value and hedge execution | Planned |

Paper and live execution scopes must remain isolated.

## 3. Coinbase

### 3.1 Implemented Capabilities

- Ed25519 authentication.
- Product and market observations.
- Account and order history.
- Exact instrument units and order preparation.
- Local preflight and venue preview.
- Expiring operator authorization.
- Durable one-send claims and send-start markers.
- Portfolio locking.
- Accepted, declined and uncertain outcome classification.
- Targeted order monitoring.
- Supervised cancellation.
- Terminal reconciliation and completion evidence.
- Recovery-aware portfolio admission.

Live trading remains feature-gated and explicitly supervised.

### 3.2 First Live Pilot

The first live pilot remains a single crypto spot limit order.

The proposed limit-price notional is up to 25 USD, subject
to the implemented execution safeguards, current balances,
fee allowance, and venue product requirements.

The operator explicitly selects and authorizes the product.

Readiness requires:

1. Replacement read-only and trading credentials.
2. Verification of permissions and portfolio identity.
3. Verification of current product trading constraints.
4. Sufficient available balance including fees.
5. Passing local preflight.
6. Passing venue preview.
7. No unresolved prior execution claims.
8. Exact, expiring operator approval.

No submission is authorized by a successful build, test,
preview, development session, or recovery operation.

### 3.3 Pilot Completion

Successful submission is not proof of execution.

The pilot must retain the original claim and observed
submission outcome, monitor the accepted order, reconcile
fills, and produce terminal evidence.

A resting order may have no fills.

Cancellation, if required, requires separate authorization
and subsequent venue observation.

## 4. Planck Paper Execution

Planck provides a controlled execution venue in which
failure scenarios can be reproduced without real-money
Coinbase orders.

### 4.1 Adapter Foundations

- Explicit execution scope and environment.
- Configured numeric symbol mappings.
- Immutable instrument economics and metadata versions.
- Checked fixed-width wire conversions.
- Day limit order encoding.
- Durable numeric client order ID allocation.
- Session identity and epoch validation.
- Report replay gap detection.

The adapter reuses the authoritative Planck Rust wire codec.

### 4.2 TCP and Report Persistence

- Bounded binary message framing.
- Explicit loopback TCP login.
- Heartbeat transmission.
- Durable report observation.
- Exclusive report journal writer ownership.
- Chained record checksums.
- Recovery of the next report sequence.
- Connection closure when framing or persistence fails.
- Mock venue and synthetic recovery tests.

The TCP session currently exposes no order or cancellation
transmission methods.

### 4.3 Durable Order Registration

Order registration binds:

- Internal client order identity.
- Numeric Planck client order identity.
- Exact Planck wire representation.
- Historical instrument specification.
- Instrument metadata version.
- Execution scope, session and venue epoch.
- Earliest eligible execution report sequence.

Registration is synchronized before being published.

An allocated numeric ID alone cannot establish a valid
registration.

A duplicate registration is rejected.

Recovery does not replace historical instrument units with
current venue configuration.

Registration is not risk authorization, a one-send claim,
or evidence of actual transmission.

### 4.4 Economic Reconciliation

The reconciler reconstructs registered orders from the
persisted report stream.

Supported observations include:

- Order acceptance.
- Order rejection.
- Incremental executions.
- Confirmed cancellation.
- Cancellation rejection.

Each accepted venue order ID is associated with exactly one
registered client order within the session and epoch.

The reconciler verifies:

- Order identity.
- Report sequence and registration boundary.
- Execution quantity and remaining quantity.
- Buy and sell price limits.
- Execution identifier consistency.
- Cancellation quantity.
- Compatible lifecycle transitions.

An exact repeated execution is economically idempotent.

Conflicting execution details block reconciliation.

A cancellation rejection does not establish cancellation.

A registered order without observed venue disposition is
not proof of a working order or of absence of submission.

Reconstruction is all-or-nothing. Invalid raw evidence
remains available for investigation.

### 4.5 Three-Journal Recovery Model

| Journal | Role |
|---|---|
| ids.journal | Durable internal-to-numeric client ID mapping |
| orders.journal | Exact registered order instructions |
| reports.journal | Numbered venue observations |

The reconciled book is a deterministic projection of
these sources.

No separate mutable terminal state file is required for
this initial projection.

The three journals must refer to consistent execution
identity and history.

Independent checksums do not establish atomic cross-file
transactions or protect against coordinated rollback.

### 4.6 Offline Acceptance Scenario

The synthetic reconciliation demonstration represents:

- Original order: ten lots.
- Accepted venue order ID.
- Incremental execution: four lots.
- Confirmed cancellation: six lots.
- Remaining open quantity: zero.
- Unique executions: one.

The example closes and recovers its three journals,
then reconstructs the same terminal economic state.

This is not yet an end-to-end order transmission test
against the actual Planck matching engine.

### 4.7 Next Milestones

1. Durable paper execution authorization.
2. Exact registered-order fingerprint.
3. Durable one-send claims for Planck.
4. Session readiness and replay-completion gate.
5. Monotonic wire client ID submission enforcement.
6. Single supervised paper order transmission.
7. Conservative handling of uncertain TCP writes.
8. Supervised cancellation claim and transmission.
9. Real Planck partial-fill and cancellation scenario.
10. Disconnect, reconnect, and terminal recovery tests.

No existing order claim may be deleted or replaced merely
to allow another transmission attempt.

## 5. riskrt Integration

riskrt owns risk approval, reservations, exposure
controls, and authoritative portfolio risk state.

Pauli owns normalized execution evidence.

The standalone integration under integrations/riskrt
provides a foundation for approval handoff.

Remaining work includes:

- Authenticated production authorization contract.
- Approval consumption and reservation lifecycle.
- Reservation retention while execution is uncertain.
- Terminal and partial execution feedback.
- Idempotent downstream application.
- Cross-system restart reconciliation.

Supervised local operator confirmation is not equivalent
to authenticated riskrt authorization.

## 6. Ecosystem Integration

| Project | Pauli relationship |
|---|---|
| Dirac | Versioned strategy and execution proposals |
| ferrumquant | Valuation and hedge calculations |
| cuPricer | Accelerated numerical valuation |
| Maxwell | Fresh market data and execution context |
| riskrt | Risk approvals, reservations and exposure |
| ferrumdesk | Verified execution accounting and reporting |
| ferrumlog | Operational and audit event aggregation |
| Faraday | Reproducible integration and deployment |

Downstream publication must use stable, scoped execution
event identifiers and support idempotent consumers.

No downstream consumer can bypass execution authorization.

Trade identity must include sufficient scope and epoch
information when published outside a single reconciled order.

## 7. Multi-Leg Execution

Future crypto relative-value strategies require:

- Parent and child execution intentions.
- Independent spot and derivative legs.
- Partial fills and rejected legs.
- Temporary unhedged exposure limits.
- Approved hedge completion.
- Margin and collateral checks.
- Recovery of incomplete strategies.

Multi-leg execution is not inherently atomic.

The execution system must not invent an unapproved
compensating trade or automatically retry uncertain orders.

## 8. Operational Limitations

### 8.1 Transport

- Loopback Planck TCP only.
- No production endpoint authentication.
- No automatic heartbeat scheduler or reconnect.
- No automatic recovery across venue epoch changes.
- No automatic order or cancellation retry.
- Socket timeouts are per blocking operation.

### 8.2 Storage

- Bounded append-only journals.
- No automatic rotation, compaction, or tail repair.
- Cooperative file locking.
- Directory synchronization intended for Unix.
- One authoritative storage location per session.
- Checksums detect corruption, not malicious rewriting.
- Complete final-record deletion requires external
  evidence to detect reliably.

### 8.3 Reconciliation

- Historical order registration is not send-start evidence.
- Observed open quantity may become stale.
- Full reconstruction currently replays all reports.
- Semantic conflicts block publication.
- No production accounting event publication yet.
- No autonomous admission based on the reconciled book.

## 9. Validation

Standard workspace validation:

    cargo fmt --all

    cargo check --offline --workspace --all-targets --locked

    cargo test --offline --workspace --locked

    cargo clippy --offline --workspace --all-targets \
        --locked -- -D warnings

Planck-specific validation:

    cargo test --offline -p pauli-planck --locked

    cargo run --offline -p pauli-planck \
        --example report_recovery --locked

    cargo run --offline -p pauli-planck \
        --example reconciled_order --locked

Coinbase feature validation:

    cargo test --offline -p pauli-submit \
        --features live-trading --locked

Compiling or testing the live feature does not authorize
submission.

## 10. Related Documentation

- [Architecture](architecture.md)
- [Persistence](persistence.md)
- [Operations](operations.md)
- [Testing](testing.md)
- [Supervised Execution](supervised-execution.md)
