# Pauli

A Rust execution gateway for durable order submission, lifecycle
management, execution reconciliation and restart recovery.

Pauli's first external execution destination is Coinbase Advanced Trade.

## Purpose

Pauli connects approved trading intentions to execution destinations.

Its responsibilities include:

- Validating execution requests and destination constraints.
- Maintaining stable client and venue order identifiers.
- Persisting execution intent before external side effects.
- Coordinating order submission and cancellation.
- Observing order status and cumulative executions.
- Normalizing and deduplicating individual fills.
- Reconciling venue evidence against local execution records.
- Recovering durable execution state after failures.

Strategy selection belongs to Dirac. Valuation and hedge calculations
belong to ferrumquant. Portfolio and pre-trade risk decisions belong
to riskrt.

Pauli owns the execution lifecycle and destination coordination.

## Development status

Pauli currently supports a supervised, single-order spot execution
workflow for Coinbase.

Implemented capabilities:

- Validated fixed-point order quantities and prices.
- Order lifecycle and execution deduplication.
- Durable journals with exclusive writer ownership.
- Restart recovery and checkpoint integrity verification.
- Coinbase Ed25519 authentication.
- Public product metadata and top-of-book observations.
- Authenticated accounts, order history and fill history.
- Client-order-ID search and uncertain-submission reconciliation
  primitives.
- Execution normalization and cumulative fill checks.
- Local preflight and Coinbase order previews.
- Digest-bound, expiring operator approval.
- Portfolio locking and durable one-send submission claims.
- Feature-gated live order submission.
- Historical monitoring of accepted orders.
- Supervised single-order cancellation.
- Durable venue evidence collection.
- Terminal execution reconciliation and checkpoint verification.

The live submission, cancellation and terminal reconciliation paths
have not yet been exercised through a complete real-order lifecycle.

Operator approval is currently supervised local authorization.
Authenticated riskrt integration is not yet implemented.

## Workspace

| Crate | Responsibility |
| --- | --- |
| pauli-core | Execution types, lifecycle, journals and replay |
| pauli-coinbase | Coinbase protocols, authentication and venue observations |
| pauli-reconcile | Fill normalization and execution reconciliation |
| pauli-recovery | Durable recovery checkpoints and integrity verification |
| pauli-intent | Trading intentions, exact decimals, preflight and previews |
| pauli-submit | Approval, submission, monitoring, cancellation and settlement evidence |

## Ecosystem

| Project | Responsibility |
| --- | --- |
| Dirac | Strategy analysis and trade proposals |
| ferrumquant | Valuation, sensitivities and hedge calculations |
| cuPricer | GPU-accelerated quantitative analytics |
| riskrt | Portfolio risk, exposure limits and execution authorization |
| Pauli | External execution and recovery |
| Planck | Controlled matching destination for integration testing |
| Maxwell | Market data ingestion and publication |
| ferrumdesk | Execution accounting, positions and operator visibility |
| ferrumlog | Centralized audit and application logging |
| Faraday | Infrastructure, deployment and integration testing |

These relationships describe the intended integrated ecosystem.
Not all service-to-service interfaces have been implemented.

## Execution lifecycle

```mermaid
flowchart TD
    D["Dirac trade proposal"] --> R["Risk approval"]
    Q["ferrumquant analytics"] --> D
    Q --> R

    R --> P["Pauli execution preparation"]
    P --> V["Local preflight and venue preview"]
    V --> A["Supervised operator approval"]
    A --> C["Durable submission claim"]
    C --> S["Single submission attempt"]

    S --> E["Accepted"]
    S --> U["Uncertain"]
    S --> N["Declined"]

    U --> H["Reconciliation by client order ID"]
    E --> M["Historical order monitoring"]
    H --> M
    M --> X["Supervised cancellation when required"]
    X --> M

    M --> F["Collect individual fill evidence"]
    F --> T["Terminal reconciliation"]
    T --> K["Verified recovery checkpoint"]

    K -. "Future accounting integration" .-> B["ferrumdesk"]
    K -. "Future completion authorization" .-> R
```

The recovery checkpoint does not currently release the conservative
next-order gate.

## Execution safety

Pauli must preserve the following invariants:

- Persist intent before attempting an external side effect.
- Never automatically resubmit an uncertain order.
- Never regenerate a client order ID merely because a request timed out.
- Bind approvals to the exact payload and enforce their expiry.
- Revalidate destination conditions before submission.
- Treat acceptance separately from execution.
- Treat cancellation acknowledgment separately from cancellation.
- Account for fills that race with cancellation.
- Preserve observed outcomes even when persistence fails.
- Retain original submission and cancellation evidence.
- Fail closed when identity or execution evidence is inconsistent.

A terminal order may still require execution and fee reconciliation.

A cancelled order may have a nonzero executed quantity.

## Numeric conventions

Quantities are represented as integer lots.

Prices are represented as integer ticks.

Instrument metadata supplies the exact quantity and price increments.

For example, an instrument with a price increment of 0.01 USD
represents a price of 100.25 USD as 10,025 ticks.

Decimal wire values must be converted using exact arithmetic.

Floating-point values must not be used to represent execution
quantities, wire prices or order identifiers.

The initial execution scope uses positive prices and base-sized
spot limit orders.

## Build requirements

- Rust 1.85 or newer.
- Cargo.
- A filesystem supporting the journal's ownership and durability
  requirements.

The workspace uses Rust edition 2024.

Commit Cargo.lock to preserve reproducible dependency resolution.

## Build and validation

```bash
cargo fmt --all
cargo check --workspace --all-targets --locked
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
```

Validate the optional live-trading feature:

```bash
cargo check -p pauli-submit \
    --all-targets \
    --features live-trading \
    --locked

cargo test -p pauli-submit \
    --features live-trading \
    --locked

cargo clippy -p pauli-submit \
    --all-targets \
    --features live-trading \
    --locked \
    -- -D warnings
```

These validation commands do not submit or cancel actual orders.

## Offline demonstrations

Create a temporary parent directory:

```bash
RUN_DIR=$(mktemp -d)
```

Demonstrate the core execution lifecycle:

```bash
cargo run -p pauli-core --example crypto_lifecycle
```

Demonstrate coordinated journal recovery:

```bash
cargo run -p pauli-core --example coordinated_recovery -- \
    "$RUN_DIR/coordinated.journal"
```

Demonstrate durable reconciliation:

```bash
cargo run -p pauli-recovery --example durable_reconciliation -- \
    "$RUN_DIR/recovery"
```

Demonstrate supervised submission using fictional venue responses:

```bash
cargo run -p pauli-submit --example supervised_transport -- \
    "$RUN_DIR/submission"
```

These examples use local state or simulated execution.
They do not transmit Coinbase orders.

## Coinbase connectivity

Coinbase credentials are stored in a local dotenv file, typically
.env_dev.

Use separate View-only and View-and-Trade API keys.

Neither credential should have Transfer permission.

Do not commit credentials, include them in source archives or print
them in diagnostic output.

Rotate any credentials that were previously exposed.

The live-trading feature must be explicitly enabled for authenticated
order submission and cancellation adapters.

Enabling the feature alone does not authorize or transmit an order.

See the supervised execution guide for operational procedures.

## Documentation

- [Architecture](docs/architecture.md)
- [Execution model](docs/execution-model.md)
- [Journal format](docs/journal-format.md)
- [Disk journal](docs/disk-journal.md)
- [Journal restart](docs/journal-restart.md)
- [Coinbase history](docs/coinbase-history.md)
- [Execution preflight](docs/preflight.md)
- [Order preview](docs/order-preview.md)
- [Cumulative reconciliation](docs/cumulative-reconciliation.md)
- [Recovery checkpoints](docs/recovery-checkpoints.md)
- [Supervised execution](docs/supervised-execution.md)

The supervised execution guide is the primary operational reference
for the Coinbase execution workflow.

## Roadmap

### Completed foundations

- Execution types and lifecycle.
- Durable journaling.
- Coinbase authentication and market observations.
- Execution normalization and recovery.
- Supervised submission.
- Historical monitoring and supervised cancellation.
- Terminal reconciliation and checkpoint recovery.

### Next milestones

- Preserve historical instrument metadata in approved plans.
- Durable execution completion records.
- Recovery-aware portfolio admission.
- Controlled sequential order execution.
- Complete uncertain-submission recovery workflow.
- Background monitoring and reconciliation supervision.
- Authenticated riskrt integration.
- Execution accounting integration with ferrumdesk.
- Dirac proposal consumption.
- Multi-leg execution coordination.
- Temporary exposure limits and hedge completion.
- Crypto derivative execution adapters.
- Operational deployment through Faraday.

The first live pilot remains restricted to a separately authorized
single spot order.
