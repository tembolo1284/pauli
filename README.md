# Pauli

A Rust execution gateway that routes orders to brokers and exchanges,
tracks their lifecycle, and reconciles fills and positions across
disconnects and restarts.

## Purpose

Pauli connects approved trading intentions to execution destinations.

Its responsibilities will include:

- Validating execution requests.
- Assigning and persisting stable client order identifiers.
- Tracking submissions, acknowledgments, cancellations and executions.
- Recovering order state after process or network failures.
- Reconciling local state with broker orders, executions and positions.
- Publishing execution events for downstream consumers.

Strategy decisions belong to Dirac. Portfolio and pre-trade risk
decisions belong to riskrt. Pauli will enforce execution constraints
and require an explicit integration contract for risk approval.

## Current implementation

This initial version contains pauli-core:

- Validated client order identifiers.
- Validated instrument identifiers.
- Positive integer quantities.
- Positive integer limit prices.
- Typed market and limit orders.
- Typed time-in-force instructions.

There are currently no network connections, broker credentials,
persistent records or live order submissions.

## Architecture direction

| Component | Responsibility |
| --- | --- |
| pauli-core | Destination-independent execution types and rules |
| Order manager | Order lifecycle and command coordination |
| Journal | Durable commands, events and recovery |
| Adapters | Destination-specific protocols and reconciliation |
| Service | Configuration, health, shutdown and operator controls |

Additional components will be added as their behavior is implemented.

## Ecosystem

| Project | Relationship |
| --- | --- |
| Dirac | Produces trading intentions |
| riskrt | Performs portfolio and pre-trade risk checks |
| Planck | Provides a controlled execution destination for testing |
| Maxwell | Supplies market data through the wider trading system |
| ferrumlog | Receives execution audit events |
| ferrumdesk | Displays orders, fills, positions and gateway health |
| Faraday | Deploys and operates the services |

## Numeric conventions

Quantities use positive integer lots.

Prices use positive integer ticks.

An instrument definition must supply the lot size, tick size,
currency and destination mapping before submission is possible.
The core order types do not infer these values from a symbol.

For example, a price of 125 ticks means 1.25 only if the instrument's
tick size is 0.01.

Floating-point values must not be used as order identifiers,
quantities or wire prices.

The initial price model supports positive prices only. Supporting
instruments that permit zero or negative prices requires an explicit
extension before those instruments can be enabled.

## Identifiers

An instrument identifier is an internal canonical key. It is not
automatically a broker symbol or exchange contract identifier.

A client order identifier identifies one logical order. It must be
persisted before external submission and must not be regenerated
merely because a request times out.

A stable identifier alone does not guarantee duplicate prevention.
Each adapter must implement recovery according to its destination's
identifier and reconciliation semantics.

## Build

Use Rust 1.85 or newer.

From the repository root:

```bash
cargo fmt --all --check
cargo check --workspace
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

Commit the generated Cargo.lock.

## Implementation sequence

1. Core order types and validation.
2. Order lifecycle and transition rules.
3. Durable journal and restart recovery.
4. Simulated adapter and failure scenarios.
5. Planck adapter.
6. Broker paper-trading adapter.
7. Restricted live deployment after operational validation.

No live adapter will be enabled by default.
