# Pauli Roadmap

## 1. Mission

Pauli is the execution gateway for the trading ecosystem.

Its responsibilities are:

- Durable order submission.
- Operator and external risk authorization.
- Venue-specific order entry.
- Order lifecycle management.
- Execution reconciliation.
- Cancellation.
- Crash recovery.
- Publication of verified execution evidence.

Pauli does not originate trading strategies, determine fair
value, or independently establish portfolio risk limits.

## 2. Ecosystem Responsibilities

| Project | Responsibility |
|---------|----------------|
| Dirac | Research, strategies and trade proposals |
| ferrumquant | Valuation, carry, basis and hedge calculations |
| cuPricer | GPU-accelerated quantitative pricing |
| riskrt | Risk limits, exposure and execution authorization |
| Pauli | Durable execution and reconciliation |
| Planck | Matching engine and controlled execution venue |
| Maxwell | Market-data ingestion and reconstruction |
| ferrumdesk | Positions, accounting and execution reporting |
| ferrumlog | Structured operational and audit logging |
| Faraday | Infrastructure, deployment and integration testing |

Each project owns its own authoritative state.

Cross-project communication should use explicit, versioned
contracts rather than shared mutable internal state.

## 3. Current Capabilities

### 3.1 Execution Core

- Fixed-point quantities and prices.
- Order lifecycle transitions.
- Execution deduplication.
- Durable journals.
- Checkpoint integrity validation.
- Deterministic recovery.
- Cumulative execution reconciliation.

### 3.2 Coinbase Adapter

- Ed25519 authentication.
- Public product discovery.
- Public market observations.
- Authenticated account observations.
- Historical order and fill retrieval.
- Targeted venue-order lookup.
- Client-order-ID recovery.
- Local preflight.
- Venue order preview.
- Feature-gated live submission.
- Targeted cancellation and monitoring.

The live adapter exists, but no real order has yet been
confirmed as submitted through the supervised pilot.

### 3.3 Supervised Execution

- Exact-payload approval.
- Approval expiry.
- Portfolio ownership locking.
- Durable one-send claims.
- Final account and product checks.
- Accepted, declined and uncertain outcome classification.
- Preservation of observed outcomes when persistence fails.
- Historical monitoring independent of approval expiry.
- Terminal settlement evidence.
- Recovery-aware portfolio admission.

Local operator authorization is not equivalent to an
authenticated external riskrt authorization.

### 3.4 Planck Paper Execution

- Binary order-entry protocol integration.
- Client identity persistence.
- Session login and resume.
- Monotonic client-order identifiers.
- Durable submission claims.
- Durable cancellation claims.
- Report persistence.
- Report sequence validation.
- Order registry.
- Reconstructed execution state.
- Same-epoch retained report recovery.

The previously demonstrated end-to-end execution scenario
established:

- Two submitted orders.
- Four matched lots.
- Six explicitly cancelled maker lots.
- No remaining open maker or taker quantity.
- Identical execution and recovery receipts.
- No submission or cancellation requests during recovery.

### 3.5 Abrupt Client Failure

The current batch adds a dedicated process-crash laboratory.

The laboratory attempts to establish the following sequence:

1. Pauli durably claims one paper submission.
2. Pauli writes the order to Planck.
3. Pauli records the completed transport write.
4. Pauli has not yet persisted an acceptance report.
5. An independent UDP market-data observation identifies
   the resting order.
6. The laboratory terminates the Pauli process with SIGKILL.
7. A replacement process recovers the saved journals.
8. Planck supplies the retained acceptance report.
9. Planck supplies the disconnect cancellation.
10. Independent verification reconstructs the terminal receipt.

The expected economic state is:

| Quantity | Lots |
|----------|------|
| Submitted | 10 |
| Executed | 0 |
| Cancelled | 10 |
| Remaining open | 0 |

The second client is an untouched control.

Recovery must append only to the affected report journal.

The remaining nine journals must be byte-identical.

Independent verification must not mutate any journal.

This scenario requires successful local integration
validation against a real Planck process.

The experiment does not simulate a power failure, venue
restart, partially written journal frame, or an ambiguous
transport write.

Planck's disconnect cancellation behavior must not be
assumed to apply to Coinbase.

## 4. First Supervised Coinbase Pilot

### 4.1 Scope

The first pilot remains intentionally small.

- One spot order.
- BTC-USD or ETH-USD.
- Approximately 10 to 25 USD of limit-price notional.
- Sufficient additional funds for the applicable fees.
- Explicit operator approval of the exact payload.
- No automatic replacement or resubmission.

The exact product, quantity, price, and notional must be
selected and approved separately.

The pilot is an execution-system validation exercise,
not a trading strategy.

### 4.2 Read-Only Preparation

Run the public product and authenticated account checks:

    chmod 600 .env_dev

    bash scripts/coinbase_pilot_readonly.sh BTC-USD

Or:

    bash scripts/coinbase_pilot_readonly.sh ETH-USD

The script refuses:

- Missing credential files.
- Symbolic-link credential files.
- Git-tracked credential files.
- Credential files not confirmed ignored by Git.
- Excessively permissive file modes.
- Products outside the pilot allowlist.

The script does not load trading credentials for use,
request order previews, submit orders, or cancel orders.

Successful read-only observations are not authorization
to trade.

The Cargo offline flag restricts Cargo dependency access.
The executed Coinbase examples still make their intended
network requests.

### 4.3 Trading Credentials

Trading credentials are not required for paper execution
or the read-only preparation step.

When the trading-key validation milestone is reached:

- Use a separately generated trading key.
- Require View and Trade permissions.
- Prohibit Transfer permission.
- Verify the intended portfolio scope.
- Keep credentials out of Git and execution artifacts.
- Never print or transmit credentials in diagnostic output.

A Git ignore check does not remove previously committed
credentials from Git history.

Previously exposed credentials must not be reused.

### 4.4 Pilot Go/No-Go Gate

Before a real submission, obtain fresh evidence for:

- Workspace and feature-gated validation.
- Successful read-only authentication.
- Trading-key permissions.
- Matching portfolio scopes.
- Available quote-currency balance.
- Product trading status.
- Product increments and minimum sizes.
- Market-data freshness.
- Exact order notional.
- Conservative fee allowance.
- Successful venue preview.
- Portfolio admission.
- Absence of unresolved execution attempts.
- Exact-payload operator approval.
- Approval expiry.
- Durable claim storage.
- Recovery and monitoring availability.

A failed check must stop the submission.

### 4.5 After Submission

An accepted submission is not a confirmed execution.

If accepted:

- Preserve the venue order identity.
- Monitor the order.
- Reconcile all cumulative fills.
- Preserve any partial-fill state.
- Obtain terminal settlement evidence.

If the outcome is uncertain:

- Keep the existing submission claim.
- Reconcile by client order identity.
- Do not automatically retransmit the order.
- Block incompatible subsequent execution.

If cancellation is separately authorized:

- Target the saved venue order identity.
- Persist cancellation intent first.
- Treat the acknowledgement as provisional.
- Continue monitoring for terminal status and racing fills.

## 5. Execution Invariants

The following invariants apply across venue adapters.

1. Persist the submission claim before transport.
2. Never release a claim merely because transport failed.
3. Treat ambiguous transport results as uncertain.
4. Never equate acceptance with execution.
5. Never equate cancellation acknowledgement with cancellation.
6. Reconcile fills independently of cancellation requests.
7. Verify order, client, product and portfolio identity.
8. Preserve cumulative quantity and value consistency.
9. Persist observed venue outcomes whenever possible.
10. Preserve recoverability when persistence subsequently fails.
11. Recover durable state before admitting new execution work.
12. Do not reuse an already claimed client order identity.
13. Do not infer that a silent venue has rejected an order.
14. Require explicit authorization before additional live actions.

## 6. Remaining Development Milestones

### Priority 1: First Coinbase Pilot

- Complete the abrupt-client-failure laboratory.
- Refresh read-only account and product observations.
- Verify a newly issued trading key.
- Inspect and validate the supervised preparation workflow.
- Prepare an exact single-order payload.
- Obtain explicit operator confirmation.
- Observe and reconcile the resulting execution.

Additional broad paper-execution features should not
unnecessarily delay the supervised single-order pilot after
its specific readiness requirements have been satisfied.

### Priority 2: Production Execution Lifecycle

- Promote operational examples into a unified command-line
  interface.
- Introduce a long-running execution supervisor.
- Periodically reconcile unresolved venue state.
- Implement bounded work queues.
- Add explicit backpressure.
- Improve shutdown and restart orchestration.
- Add operational health reporting.

### Priority 3: Cross-Project Authorization

- Version the Dirac proposal contract.
- Version the riskrt approval contract.
- Bind approvals to exact execution payloads.
- Authenticate external approvals.
- Preserve single-use approval consumption.
- Maintain durable cash and inventory reservations.
- Reconcile risk reservations against venue execution.

Existing offline integration work does not by itself
establish production authorization.

### Priority 4: Market Data and Accounting

- Consume validated Maxwell observations.
- Detect stale market-data sequences.
- Preserve venue execution identities.
- Publish terminal execution records to ferrumdesk.
- Reconcile cash, holdings and fees.
- Integrate structured ferrumlog events.
- Exercise cross-project deployment through Faraday.

### Priority 5: Multi-Leg Execution

- Represent strategy and individual leg identities.
- Track approved and remaining quantities per leg.
- Track independently submitted and filled quantities.
- Model temporary unhedged exposure.
- Consume hedge-completion instructions.
- Enforce riskrt exposure limits.
- Reconcile partial fills across all legs.
- Define explicit recovery and unwind policies.

A multi-leg strategy must never be represented as an
atomic venue operation unless the venue actually provides
that atomicity.

### Priority 6: Derivatives

- Dated futures.
- Perpetual futures.
- Funding observations.
- Margin and collateral controls.
- Derivative position reconciliation.
- Basis and carry execution.

Valuation belongs to ferrumquant.

Risk limits and reservations belong to riskrt.

Strategy selection belongs to Dirac.

Execution and reconciliation belong to Pauli.

## 7. Known Limitations

### Venue Connectivity

- The first live pilot remains unexercised.
- Venue-specific recovery guarantees are not interchangeable.
- Blocking HTTP is retained for the initial Coinbase workflow.

### Authorization

- Operator confirmation is supervised local authorization.
- Production authenticated riskrt integration remains open.
- Local portfolio locking only coordinates cooperating processes.

### Accounting

- Fee allowances require fresh venue validation.
- Complete cash movement and position reconciliation remain open.
- Production ferrumdesk publication remains open.

### Storage

- Journal rotation and compaction remain open.
- Replication and automatic tail repair remain open.
- Integrity checksums are not cryptographic signatures.
- A missing complete terminal journal frame may require an
  independent observation to detect.

### Failure Testing

Additional cases include:

- Ambiguous transport writes.
- Failure before write-outcome persistence.
- Storage exhaustion.
- Synchronization failure.
- Corrupted journal frames.
- Process termination during report persistence.
- Venue restart and epoch change.
- Retention exhaustion.
- Lost or reordered market data.

## 8. Engineering Principles

Prefer:

- Single ownership of mutable execution state.
- Explicit lifecycle transitions.
- Fixed-point arithmetic.
- Bounded resource use.
- Deterministic replay.
- Conservative transport classification.
- Auditable authorization.
- Minimal venue-specific assumptions.
- Fail-closed admission.

Latency optimization must preserve these invariants.

## 9. Documentation

- [Architecture](architecture.md)
- [Operations](operations.md)
- [Persistence](persistence.md)
- [Testing](testing.md)
- [Order preview](order-preview.md)
- [Supervised execution](supervised-execution.md)

Keep the execution guide and this roadmap consolidated
rather than creating a separate guide for each experiment.

