# Pauli Roadmap

## 1. Purpose

Pauli is the durable execution gateway for the trading and
research ecosystem.

Its responsibilities are:

- Accepting execution requests.
- Validating destination-specific execution constraints.
- Binding authorization to an exact order.
- Persisting submission and cancellation intent.
- Transmitting orders through destination adapters.
- Observing venue responses and execution reports.
- Reconciling fills and terminal order states.
- Recovering execution state after interruption.
- Publishing verified execution evidence to other systems.

Pauli does not select investment strategies, calculate
portfolio risk limits independently, or act as the
authoritative accounting ledger.

This document records implementation status, known
limitations and development priorities.

## 2. Ecosystem Responsibilities

| System | Responsibility |
|--------|----------------|
| Dirac | Research, market analysis, relative-value strategies and trade proposals |
| ferrumquant | Instrument valuation, pricing, Greeks and hedge calculations |
| cuPricer | GPU-accelerated numerical pricing and simulation |
| riskrt | Pre-trade authorization, reservations, exposure, collateral and margin |
| Pauli | Durable execution, venue communication and reconciliation |
| Planck | Matching engine and controlled execution venue |
| Maxwell | Market-data ingestion, reconstruction and publication |
| ferrumdesk | Positions, balances, execution accounting and P&L |
| ferrumlog | Structured logging, event observation and audit support |
| Faraday | Deployment, infrastructure and system integration testing |

Pauli must preserve execution identity across these
boundaries without making assumptions about another
system's internal state.

## 3. Status Definitions

| Status | Meaning |
|--------|---------|
| Implemented | Code and automated tests exist |
| Offline verified | Simulated or controlled offline tests have passed |
| Integration candidate | Implemented; real-process integration validation is pending |
| Unexercised live | Live destination implementation exists but has not transmitted a real order |
| Planned | Development remains outstanding |

Successful compilation alone does not establish
operational execution correctness.

## 4. Core Execution Capabilities

| Capability | Status |
|------------|--------|
| Exact fixed-point quantities and prices | Offline verified |
| Order lifecycle management | Offline verified |
| Execution deduplication | Offline verified |
| Durable execution journals | Offline verified |
| Journal locking and restart recovery | Offline verified |
| Deterministic coordinator replay | Offline verified |
| Recovery checkpoint integrity | Offline verified |
| Venue-scoped execution identity | Offline verified |
| Venue-specific order translation | Offline verified |
| Exact payload-bound authorization | Offline verified |
| Durable one-send submission claims | Offline verified |
| Durable submission outcome storage | Offline verified |
| Conservative uncertain-response handling | Offline verified |
| Durable cancellation intent | Offline verified |
| Terminal reconciliation | Offline verified |
| Recovery-aware admission | Offline verified |
| Continuous execution service | Planned |

## 5. Coinbase Execution

### 5.1 Implemented capabilities

- Ed25519 API authentication.
- Public product metadata.
- Top-of-book observation.
- Authenticated account and balance observation.
- Historical order and fill retrieval.
- Targeted venue-order lookup.
- Client-order-ID recovery.
- Exact decimal validation.
- Local execution preflight.
- Venue preview and preview evidence.
- Portfolio identity checks.
- Operator approval.
- Durable submission claims.
- Feature-gated live submission transport.
- Conservative submission response classification.
- Accepted-order monitoring.
- Supervised cancellation.
- Cumulative execution reconciliation.
- Terminal completion evidence.
- Recovery-aware portfolio admission.

### 5.2 Current live status

No real Coinbase order has been submitted through Pauli.

The replacement read-only Ed25519 credential has been
verified successfully.

A trading credential is not required for development of
the Planck laboratory.

Live trading credentials must remain local and excluded
from version control.

### 5.3 Initial supervised pilot

The intended first pilot is a separately authorized
small spot order, approximately 25 USD of BTC-USD
or ETH-USD.

This is a development objective, not an instruction
to submit an order.

Before that pilot, verify:

1. The selected portfolio identity.
2. The required permissions.
3. Sufficient available quote balance.
4. Adequate additional balance for applicable fees.
5. Current product and order constraints.
6. Current market observations.
7. A fresh venue preview.
8. An exact, unexpired operator approval.
9. Availability of the durable execution directory.
10. Absence of unresolved execution claims.
11. Availability of monitoring and reconciliation.
12. Explicit authorization to transmit the order.

The first pilot must remain supervised.

No automatic retry is permitted following an ambiguous
submission outcome.

## 6. Planck Execution Adapter

### 6.1 Implemented capabilities

The Planck adapter supplies a second independent
execution destination.

Its implemented capabilities include:

- Protocol version 4 order-entry translation.
- Exact integer price and quantity conversion.
- Explicit symbol mappings.
- Scoped logical client order identities.
- Durable monotonic wire-client-order-ID allocation.
- Connection and session identity validation.
- Venue epoch validation.
- Report sequence tracking.
- Replay gap detection.
- Venue client-order-ID high-water validation.
- Durable report storage.
- Durable order registration.
- Historical reconciliation.
- Supervised paper-order approval.
- One-send submission claims.
- Durable local write outcomes.
- Supervised cancellation approval.
- One-send cancellation claims.
- Cancellation inspection.
- Partial-fill and cancellation-race handling.

These execution mechanisms have been exercised using
controlled offline venue simulations.

### 6.2 Destination isolation

The current Planck paper transport is deliberately
loopback-only.

It does not use Coinbase credentials or communicate
with Coinbase.

The experimental transport supports the explicitly
implemented Planck order types only.

Unsupported order types, quantities, prices, symbol
mappings or execution environments must fail closed.

### 6.3 Durable client state

Each fictional Planck client owns five journals:

| Journal | Purpose |
|---------|---------|
| ids.journal | Durable client-order-ID mapping |
| reports.journal | Sequenced destination observations |
| orders.journal | Registered order identities and terms |
| claims.journal | Submission claims and write outcomes |
| cancels.journal | Cancellation claims and write outcomes |

Journal recovery proceeds in dependency order.

No missing journal may be silently recreated during
recovery.

A new experiment uses a new directory rather than
deleting or reusing earlier execution claims.

## 7. Planck Integration Laboratory

### 7.1 Session connectivity laboratory

Entry point:

    scripts/planck_paper_lab.py

The laboratory starts an isolated Planck process with:

- Dynamically allocated loopback endpoints.
- Two independent fictional client identities.
- Disposable local login credentials.
- Durable venue journaling.
- Retained execution reports.
- Bounded startup and connection experiments.
- Preserved diagnostic artifacts.

The login probe verifies:

- Rejection of incorrect credentials.
- Successful restricted authentication.
- Independent client sessions.
- Duplicate-session rejection.
- Empty order history.
- Same-epoch reconnect behavior.

The login-only probe does not transmit order or
cancellation frames.

The initial laboratory batch has been reported passing
local validation.

### 7.2 Real-engine execution laboratory

Entry point:

    scripts/planck_paper_execution.py

Rust example:

    crates/pauli-planck/examples/planck_paper_execution.rs

The execution scenario creates two independent durable
Pauli clients against the actual local Planck engine.

The expected transaction is:

| Participant | Side | Submitted | Filled | Cancelled | Open |
|-------------|------|-----------|--------|-----------|------|
| Maker | Buy | 10 | 4 | 6 | 0 |
| Taker | Sell | 4 | 4 | 0 | 0 |

The fictional price is 10,004 ticks.

The execution experiment verifies:

1. Fresh authenticated venue sessions.
2. A common venue epoch.
3. Durable registration of both orders.
4. Synthetic paper-only order approval.
5. A persisted submission claim before each send.
6. Actual venue acceptance of the maker.
7. Submission of the crossing taker.
8. Durable receipt of both execution observations.
9. A common match identifier.
10. Agreement on price and executed quantity.
11. Correct maker and taker liquidity roles.
12. Binding cancellation to the accepted maker order.
13. A persisted cancellation claim before transmission.
14. Explicit venue cancellation of the remaining six lots.
15. Quantity conservation.
16. Terminal reconciliation.

The laboratory then terminates the execution client
process and starts an independent recovery process.

The recovery process:

- Reopens both complete five-journal stores.
- Reconstructs the execution histories.
- Verifies saved submission outcomes.
- Verifies saved cancellation evidence.
- Recomputes terminal economics.
- Reconnects using recovered venue checkpoints.
- Verifies the expected venue high-water marks.
- Compares the recovered and original receipts.
- Transmits no additional orders or cancellations.

Status: integration candidate pending local validation
of the newly implemented scenario.

### 7.3 Laboratory artifacts

Each invocation preserves an independent directory under:

    artifacts/planck-paper-execution/

The artifacts include:

- Planck venue logs.
- Execution client logs.
- Recovery client logs.
- Venue journals.
- Both clients' durable Pauli journals.
- Execution and recovery receipts.
- Machine-readable experiment results.

Disposable local credentials are removed during normal
cleanup.

The laboratory is not a production process supervisor.

Abrupt termination outside normal cleanup may require
manual process inspection.

The current successful-scenario recovery experiment
resumes a fully caught-up client while the venue remains
running.

It does not yet demonstrate recovery of execution reports
missed during an interrupted order lifecycle or recovery
across a Planck venue restart.

## 8. Execution Invariants

These invariants apply across destinations.

### 8.1 Identity

An execution belongs to one explicit combination of:

- Destination.
- Execution environment.
- Venue instance.
- Account.
- Portfolio.
- Logical client order identity.
- Destination order identity, when known.

Execution identities from different sessions or
destinations must not be conflated.

### 8.2 Authorization

Approval must bind the exact destination order and
its relevant execution constraints.

Authorization must expire.

An approval is not itself a submission.

The currently implemented synthetic and supervised
local approvals are not equivalent to authenticated
riskrt authorization.

### 8.3 Submission

Persist the claim before transmission.

Never automatically resubmit after an ambiguous outcome.

A successful local write does not establish venue
acceptance.

Venue acceptance does not establish a fill.

Outcome persistence failure must not erase the
observed transport outcome.

### 8.4 Observation

Only validated venue observations may advance the
execution lifecycle.

Execution reports must be bound to the correct order.

Duplicate executions must not change cumulative fills.

Conflicting duplicate executions must fail closed.

Missing sequence ranges must block publication of
unverified state.

### 8.5 Cancellation

Cancellation must target the accepted venue order.

Persist cancellation intent before the request.

A cancellation write or acknowledgment is not proof
of a terminal cancellation.

Fills may race with cancellation.

Filled quantity plus cancelled quantity plus open
quantity must equal the original accepted quantity,
subject to supported venue semantics.

### 8.6 Recovery

Recover durable state before permitting additional
execution activity.

An unresolved outcome must remain unresolved until
sufficient evidence becomes available.

Expired approval must not prevent historical
observation or reconciliation.

Existing claims must not be deleted merely to enable
another attempt.

## 9. Near-Term Planck Development

### P1. Validate completed execution scenario

Run the actual two-client Planck experiment.

Verify both terminal receipts and the underlying
durable histories.

### P2. Recover missing venue reports

Introduce interruption after acceptance or execution
but before observation persistence.

Reconnect from the last durable report checkpoint.

Verify that retained venue reports are recovered once
and reconciled without an order resend.

### P3. Disconnect cancellation recovery

Leave a partially filled maker order working.

Interrupt the session.

Verify that the venue's disconnect cancellation is
observed and reconciled after reconnection.

Do not conflate disconnect cancellation with successful
explicit cancellation.

### P4. Venue restart and epoch policy

Exercise a Planck process restart using the venue's
durable journal.

Determine whether recovered venue identity, report
epochs and retained sequences support safe resume.

Unknown or changed epoch semantics must fail closed
until explicitly reconciled.

### P5. Failure-injection laboratory

Introduce controlled failures involving:

- Claim persistence.
- Transmission interruption.
- Outcome persistence.
- Report journal persistence.
- Partial fills.
- Cancellation response loss.
- Replay gaps.
- Journal corruption.
- Process interruption.

### P6. Generalize the adapter and service

Promote the validated example workflow into reusable
execution components.

Support bounded supervision, explicit commands,
structured observations and recovery-aware admission.

## 10. Coinbase Development Priorities

Coinbase execution remains a parallel development track.

### C1. Read-only operational preparation

Keep authenticated account, product and market checks
exercised without trading permission.

Confirm that the intended portfolio has appropriate
available balances and supported order constraints.

### C2. Supervised live pilot

After separate operator authorization, exercise the
feature-gated live path with one narrowly scoped spot
order.

Use fresh preview, exact approval, durable claim
persistence and supervised monitoring.

### C3. End-to-end live reconciliation

Verify the observed fill or terminal cancellation.

Reconcile execution quantities, costs, fees and
destination observations.

Publish terminal completion evidence only after all
required consistency checks.

### C4. Sequential supervised execution

Validate that completed execution releases the
appropriate admission gate without releasing unresolved
or conflicting claims.

### C5. Continuous supervision

Introduce ongoing observation, bounded polling,
operational alerting and explicit recovery workflows.

Do not equate continuous monitoring with automatic
authorization to trade.

## 11. Riskrt Integration

### 11.1 Current boundary

The offline integration work demonstrates durable
approval, reservation and execution handoff patterns.

The production execution gateway must not claim that
authenticated riskrt integration is complete.

### 11.2 Next steps

- Versioned approval contract.
- Authenticated approval provenance.
- Exact execution payload fingerprint.
- Approval expiry and revocation.
- Reservation consumption.
- Duplicate approval prevention.
- Reservation retention during uncertain execution.
- Partial-fill exposure updates.
- Terminal reservation release.
- Margin and collateral validation for derivatives.

Riskrt remains the authority for portfolio-level
risk approval.

Pauli remains the authority for a request's local
execution progression.

## 12. Ferrumdesk Integration

Future verified execution publication must preserve:

- Destination and account identity.
- Logical and venue order identity.
- Execution identity.
- Instrument and side.
- Executed quantity.
- Exact execution price.
- Execution timestamp and sequence.
- Fee amount and currency, where available.
- Reconciliation and provenance information.

Ferrumdesk remains the authoritative accounting system.

Pauli must not silently invent cash movements, fees,
balances or positions.

A natural integration test is to publish the two
verified Planck execution observations to ferrumdesk
and verify equal and opposite position changes.

Publication and replay must be idempotent.

## 13. Dirac and Ferrumquant Integration

Dirac produces proposed trades and strategy decisions.

Ferrumquant provides valuation, hedge calculations,
basis analysis and numerical pricing.

Riskrt reviews and authorizes the proposed execution.

Pauli receives an explicitly authorized executable
request.

The long-term research focus includes:

- Spot and futures relative value.
- Cash-and-carry.
- Reverse cash-and-carry.
- Perpetual funding.
- Dated futures basis.
- Options and volatility relative value.
- Multi-instrument hedging.

Pauli should remain independent of the internal
implementation of these strategies.

GPU pricing belongs in cuPricer and ferrumquant,
not directly in the execution transport.

## 14. Multi-Leg Execution

Multi-leg execution does not imply venue-level
atomicity.

A first-leg fill may create temporary unhedged exposure.

Pauli must represent:

- Proposal and leg identities.
- Approved quantities.
- Submitted quantities.
- Executed quantities.
- Open quantities.
- Unhedged exposure.
- Hedge completion state.
- Uncertain submission state.
- Cancellation state.
- Terminal outcome.

Riskrt must specify permitted temporary exposure and
the conditions under which further action is authorized.

No automatic compensating trade may be inferred merely
from incomplete execution.

Multi-leg execution remains planned.

## 15. Maxwell, Faraday and Ferrumlog Integration

### Maxwell

Use validated market-data observations for execution
preparation and market-condition checks.

Market-data identity, freshness and recovery status
must be explicit.

### Faraday

Promote the Planck laboratory into a reproducible
cross-system integration workflow.

Future scope includes:

- Containerized service orchestration.
- Independent client and venue processes.
- Private network deployment.
- Controlled network interruption.
- Journal and artifact preservation.
- End-to-end financial reconciliation gates.
- AWS integration testing.

### Ferrumlog

Publish structured, appropriately redacted execution
events covering:

- Approval decisions.
- Durable claims.
- Submission and cancellation outcomes.
- Venue observations.
- Recovery transitions.
- Reconciliation results.
- Operational errors.

API credentials and authentication tokens must never
be published to observability systems.

## 16. Known Limitations

### 16.1 Execution breadth

- Initial Coinbase execution remains narrowly scoped.
- No general derivative adapter is complete.
- No general multi-leg execution coordinator exists.
- No unrestricted remote Planck execution is enabled.
- No general order amendment or replacement workflow
  has been validated.

### 16.2 Recovery

- Automatic order resubmission is prohibited.
- General missing-report and venue restart recovery
  require further integration scenarios.
- Cross-epoch execution recovery is not assumed safe.
- Historical journals require supported formats and
  intact integrity checks.
- Recovery of incomplete laboratory experiments is
  not automated by the completed-scenario launcher.

### 16.3 Accounting

- Destination accounting and fee-currency coverage
  remain incomplete.
- Ferrumdesk is not yet the sink for this laboratory's
  execution evidence.
- Full portfolio cash and margin reconciliation is
  not complete.

### 16.4 Storage

- General journal rotation and compaction remain future
  work.
- Checksums are integrity mechanisms, not signatures.
- Journal tail loss requires an external durability or
  sequencing boundary to detect reliably.
- Locks coordinate cooperating participants.
- Experimental receipts are supplementary evidence,
  not substitutes for durable execution journals.

### 16.5 Operations

- Current operational workflows are primarily examples
  and laboratory scripts.
- The laboratory is not a production supervisor.
- No unrestricted automated live trading is authorized.
- Remote production deployment requires additional
  security, authentication and operational controls.

## 17. Recommended Development Sequence

1. Validate the actual Planck two-client execution scenario.
2. Complete missing-report recovery and disconnect tests.
3. Exercise Planck venue restart and epoch handling.
4. Expand failure-injection coverage.
5. Publish reconciled Planck executions to ferrumdesk.
6. Integrate the validated scenario into Faraday.
7. Complete the separately supervised Coinbase pilot.
8. Expand authenticated riskrt authorization.
9. Connect Dirac proposal intake.
10. Promote Pauli into a continuously supervised service.
11. Introduce multi-leg execution and derivative adapters.

The Coinbase pilot is a parallel milestone. It need not
wait for every Planck or Faraday enhancement, but its
own operational readiness gates must be satisfied.

## 18. Validation

Rust workspace:

    cargo fmt --all
    cargo check --offline --workspace --all-targets --locked
    cargo test --offline --workspace --locked
    cargo clippy --offline --workspace --all-targets --locked -- -D warnings

Python laboratory tests:

    python3 -B -m unittest discover \
        -s scripts/tests \
        -p 'test_planck_paper*.py' \
        -v

Coinbase feature-gated compilation and tests must remain
separate from actual live execution.

No validation command may inadvertently submit a real
Coinbase order.

## 19. Related Documentation

- [Architecture](architecture.md)
- [Operations](operations.md)
- [Testing](testing.md)
- [Supervised Execution](supervised-execution.md)
