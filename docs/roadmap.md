# Pauli Roadmap

## 1. Purpose

This document records what Pauli does today, what it
deliberately does not do yet, and the order in which the gaps
are expected to close.

It is the single home for limitations. Other documents link
here instead of repeating them.

## 2. Status Definitions

| Status | Meaning |
|--------|---------|
| Implemented | Code exists and has tests |
| Unexercised | Implemented, never run against the real venue |
| Planned | Designed in outline, no code |

## 3. Current State

| Capability | Status |
|------------|--------|
| Order types, lifecycle, deduplication | Implemented |
| P1 codec, journal, locking, restart | Implemented |
| Coordinator and deterministic replay | Implemented |
| Coinbase Ed25519 authentication | Implemented |
| Public product and top-of-book reads | Implemented |
| Account, order, and fill history reads | Implemented |
| Order lookup and client-order-ID search | Implemented |
| Submission response classification | Implemented |
| Execution normalization and cumulative check | Implemented |
| Recovery checkpoints | Implemented |
| Intent, exact decimals, preflight | Implemented |
| Coinbase order preview and preview evidence | Implemented |
| Plans, operator approval, one-send claims | Implemented |
| Portfolio locking | Implemented |
| Live submission | Unexercised |
| Order monitoring | Unexercised |
| Supervised cancellation | Unexercised |
| Terminal reconciliation | Unexercised |
| Durable completion records | Implemented |
| Continuously running execution service | Planned |
| riskrt, Dirac, ferrumdesk, Planck, Maxwell integration | Planned |

## 4. Known Limitations

### 4.1 Scope

- One order at a time per portfolio.
- Spot only. Post-only GTC limit buys of BTC-USD, ETH-USD, or
  SOL-USD, with limit-price notional between 1 and 25 USD.
- No sells, market orders, order replacement, or amendment.
- No trade corrections or execution busts.
- No multi-leg coordination.

### 4.2 Authorization

- Risk approval is a local record. There is no authenticated
  riskrt contract.
- Operator confirmation is an audit record, not cryptographic
  identity.
- Approval consumption, revocation, and replay protection
  beyond the client-order-ID claim are not implemented.

### 4.3 Admission and Recovery

- A completion record does not release the next-order gate.
  After one live attempt, another attempt for the same
  portfolio is refused until the policy is extended.
- The uncertain-submission recovery workflow is manual.
- The supervised workflow does not write a running core
  journal. The terminal checkpoint is reconstructed afterward.
- Monitoring is a single observation per command. There is no
  background supervision.

### 4.4 Accounting

- Balances are checked, not reserved.
- The fee buffer is a configured allowance, checked against a
  preview estimate. It is not a verified fee schedule.
- Commissions are compared numerically. Fee currency, cash
  movement, wallet balances, and P&L are not reconciled.
- Nothing is posted to ferrumdesk.

### 4.5 Storage

- No journal rotation, compaction, tail repair, or replication.
- Loss of a complete final journal frame is undetectable from
  the file alone.
- Checksums detect modification and are not signatures.
- Directory-entry durability is implemented on Unix only.
- Locks coordinate cooperating Pauli processes only.

### 4.6 Engineering

- No service binary or command-line tool. Workflows run as
  examples.
- Blocking HTTP only.
- No continuous integration and no pinned toolchain.
- One intermittent test race. See [Testing](testing.md).

## 5. Next Milestones

In intended order:

1. First supervised real-order pilot, restricted to a
   separately authorized single spot order.
2. Recovery-aware portfolio admission, so that verified
   completion can release the next-order gate.
3. Controlled sequential order execution.
4. Complete uncertain-submission recovery workflow.
5. Background monitoring and reconciliation supervision.
6. Authenticated riskrt integration.
7. Execution accounting integration with ferrumdesk.
8. Dirac proposal consumption.
9. Multi-leg execution coordination, with temporary exposure
   limits and hedge completion.
10. Crypto derivative execution adapters.
11. Operational deployment through Faraday.

## 6. Engineering Backlog

Smaller items that do not belong to a milestone:

- Isolate the subprocess lock test to remove the test race.
- Add a continuous integration workflow and a
  `rust-toolchain.toml`.
- Inject write and synchronization failures into journal
  tests.
- Add property-based tests for the codec, the decimal parser,
  and the journal reader.
- Promote the examples that operators depend on into a single
  command-line tool with stable arguments.
- Use Planck as a controlled destination for integration
  tests, so the submission path can be exercised without
  Coinbase.

## 7. Design Direction for the Service

The execution service should favor predictable ownership and
recoverability over concurrency.

- A single owner of mutable execution state.
- Bounded command and observation queues.
- Venue I/O on separate tasks.
- Explicit backpressure and controlled shutdown.
- Durable recovery before accepting new execution work.

Asynchronous or lower-latency paths come after the execution
invariants are preserved under the simpler model.

A multi-leg proposal is not an atomic venue order. Execution
of one leg can create material exposure before another
completes, and Pauli must represent each leg's approved,
submitted, executed, and remaining quantity explicitly.

## 8. Related Documentation

- [Architecture](architecture.md)
- [Operations](operations.md)
- [Testing](testing.md)
