# Pauli architecture

## Goal

Pauli turns approved trading intentions into tracked destination
orders and normalized execution events.

The initial external trading target is crypto spot.

## Current implementation

All current behavior is local and in memory.

| Module | Responsibility |
| --- | --- |
| Core types | Validated identifiers, quantities and prices |
| execution | Normalized incremental fills |
| instrument | Exact decimal units and destination symbol mapping |
| lifecycle | State transitions and execution deduplication |
| manager | Bounded collection of retained orders |
| replay | Reconstruction from contiguous in-memory records |

The examples perform no network operations.

## Planned service flow

1. Receive a trading intention.
2. Resolve account, destination and instrument metadata.
3. Validate risk approval and execution constraints.
4. Persist the order and submission intent.
5. Submit through an adapter.
6. Normalize and persist destination responses.
7. Apply lifecycle changes.
8. Publish execution events and operational state.

The durable journal, adapter, risk integration and publishing paths
are not yet implemented.

## Responsibility boundaries

Dirac owns strategy decisions.

riskrt owns portfolio and pre-trade risk decisions.

Pauli owns destination order coordination and execution state.

Maxwell owns market data ingestion and normalization.

Planck provides a controlled matching destination for integration
tests and failure scenarios.

ferrumlog receives audit events.

ferrumdesk provides operator visibility and controls.

Faraday deploys and monitors the services.

ferrumquant and cuPricer supply analytics when required by strategies
or risk calculations.

## Replay contract

Replay starts at sequence 1 and requires contiguous records.

A sequence gap, repeated sequence, unknown order or invalid transition
fails reconstruction.

Reconstruction builds fresh state. A failed replay does not replace
an existing manager.

Repeated execution delivery is valid when it has a new record
sequence and an identical execution identifier and payload.

Replay does not send orders.

The current records are Rust values in memory. There is no
serialization format, checksum, file recovery or disk synchronization.

## Instrument contract

Each instrument defines:

- A canonical internal identifier.
- A destination symbol.
- An exact quantity increment.
- An exact price increment.
- A minimum order quantity in internal lots.

Example increments are not authoritative destination metadata.

Minimum notional, maximum quantity, supported order instructions,
fees and metadata versioning require further implementation.

## Recovery direction

Local replay reconstructs what Pauli recorded.

Destination reconciliation determines what the destination accepted
and executed.

Both are required after restart. A locally pending or uncertain order
must not be blindly resubmitted.

Reconciliation must eventually account for open orders, completed
orders, executions, balances and positions.

## Storage direction

The durable journal will require:

- Versioned records.
- Contiguous sequence numbers.
- Explicit record boundaries and integrity checks.
- A defined durability policy before external side effects.
- Detection of truncated or corrupt records.
- Exclusive writer ownership.
- A retention policy preserving recovery and deduplication.

## Operational direction

The first service version should have one owner for mutable execution
state and bounded queues between I/O tasks and that owner.

Before live trading, it must provide connection health, reconciliation,
risk enforcement, balance handling and operator shutdown controls.
