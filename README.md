# Pauli

Cross-project development priorities are governed by `faraday/docs/integration_design.md`.

A Rust execution gateway for durable order submission, lifecycle
management, execution reconciliation, and restart recovery.

Pauli turns an approved trading intention into one tracked
destination order and a verified record of what executed.

Its first external destination is Coinbase Advanced Trade spot.

## Architecture

```mermaid
flowchart LR
    DIRAC["Dirac - Planned"] -.-> RISK["riskrt - Planned"]
    RISK -.-> INTENT["Intent and Preflight"]

    INTENT --> PLAN["Approved Plan"]
    PLAN --> CLAIM["One-Send Claim"]
    CLAIM --> SEND["Single Submission"]
    SEND --> VENUE["Coinbase"]

    VENUE --> MON["Monitor and Cancel"]
    MON --> REC["Terminal Reconciliation"]
    REC --> CHK["Verified Checkpoint"]

    CHK -.-> DESK["ferrumdesk - Planned"]
```

See [Architecture](docs/architecture.md) for the complete design.

## Capabilities

- Fixed-point quantities in lots and prices in ticks.
- Explicit order lifecycle with execution deduplication.
- Checksummed append-only journal with exclusive writer ownership.
- Deterministic replay and restart recovery.
- Coinbase Ed25519 authentication and bounded paginated reads.
- Exact-decimal preflight and Coinbase order previews.
- Digest-bound, expiring operator approval.
- Portfolio locking and durable one-send submission claims.
- Feature-gated live submission and single-order cancellation.
- Bracketed venue evidence and terminal reconciliation.
- Immutable recovery checkpoints and durable completion records.

## Design Principles

- Persist intent before any external side effect.
- Never automatically resubmit an uncertain order.
- Treat acceptance, execution, and cancellation as separate facts.
- Fail closed when identity or evidence is inconsistent.
- Exact arithmetic. No floating-point values in the execution path.
- Single owner of mutable execution state.
- Bounded reads, bounded files, and bounded retained orders.
- Safe Rust. `unsafe_code` is forbidden across the workspace.

## Workspace

The workspace contains seven library crates. There is no long-running
service binary yet. Every workflow is driven through examples.

| Crate | Responsibility |
|-------|----------------|
| `pauli-core` | Order types, lifecycle, journal, and replay |
| `pauli-coinbase` | Coinbase authentication, reads, and response classification |
| `pauli-reconcile` | Fill normalization and cumulative comparison |
| `pauli-recovery` | Immutable reconciliation checkpoints |
| `pauli-intent` | Intent, exact decimals, preflight, and previews |
| `pauli-submit` | Approval, submission, monitoring, cancellation, and completion |
| `pauli-planck` | Planck paper execution, registry and replay |

## BTC-USD IOC preview

The example plans a marketable limit buy with a $25 modeled cap.
The fixture runs offline. Only the separate View-only mode contacts
Coinbase. Neither mode can submit or cancel.

    cargo test --offline --locked -p pauli-intent --example ioc_preview
    cargo run --offline --locked -p pauli-intent --example ioc_preview -- --offline

## Quick Start

Build and validate the workspace:

```bash
cargo build --workspace --locked
cargo test --workspace --locked
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
```

Run the complete offline order lifecycle:

```bash
RUN_DIR=$(mktemp -d)

cargo run -p pauli-submit --example complete_order -- \
    demo "$RUN_DIR/completion"
```

The demo approves, submits through a simulated transport,
reconciles a partially filled and cancelled order, publishes a
terminal checkpoint, and records durable completion.

It loads no credentials and sends no network requests.

See [Quick Start](docs/quick_start.md) for the guided tour.

## Live Trading Boundary

Default builds cannot transmit an order or a cancellation.

The authenticated order adapters compile only with the
`live-trading` feature of `pauli-submit`.

Enabling the feature does not authorize or transmit anything.
A real order additionally requires a fresh passing preview, explicit
operator authorization and a separate submission decision.

Two supervised Coinbase BTC-USD post-only GTC buys settled.
Both passed terminal verification and independent wallet replay.
Live cancellation remains untested by these pilots.

See [Operations](docs/operations.md) before using real credentials.

## Ecosystem

| Project | Responsibility |
|---------|----------------|
| Dirac | Strategy analysis and trade proposals |
| ferrumquant | Valuation, sensitivities, and hedge calculations |
| cuPricer | GPU-accelerated quantitative analytics |
| riskrt | Portfolio risk, exposure limits, and execution authorization |
| Pauli | External execution and recovery |
| Planck | Controlled matching destination for integration testing |
| Maxwell | Market data ingestion and publication |
| ferrumdesk | Execution accounting, positions, and operator visibility |
| ferrumlog | Centralized audit and application logging |
| Faraday | Infrastructure, deployment, and integration testing |

This table describes the intended integrated ecosystem.
Planck paper execution is implemented. Cross-project acceptance is gated.

## Documentation

| Document | Description |
|----------|-------------|
| [Quick Start](docs/quick_start.md) | Build, offline tour, and example index |
| [Architecture](docs/architecture.md) | Crates, lifecycle, invariants, and boundaries |
| [Persistence](docs/persistence.md) | Journal, checkpoint, and evidence file formats |
| [Operations](docs/operations.md) | Credentials and the supervised Coinbase workflow |
| [Testing](docs/testing.md) | Test organization, commands, and known issues |
| [Roadmap](docs/roadmap.md) | Status, limitations, and next milestones |

## Development Status

Part 5A is complete. The BTC-USD marketable IOC planning and View-only preview were validated on System76. IOC submission remains unauthorized and unimplemented.

Part 5B covers housekeeping and offline build stabilization. The supervised BTC-USD
pilot ran on WSL, Pop!_OS and native macOS on Apple silicon.
Follow the [single-host handoff](docs/operations.md#changing-the-execution-host)
before switching machines.

Run `bash scripts/check_offline.sh` for the consolidated offline regression suite.

Pauli supports a supervised, single-order spot workflow.

The offline path is exercised end to end by the test suite and
the offline demo.

Part 6 starts when Revision 0.5 Gate 2 opens. The first target is
the local paper workflow with deterministic recovery.

See the [Roadmap](docs/roadmap.md) for implementation priorities.
