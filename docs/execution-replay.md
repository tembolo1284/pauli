# Offline Coinbase execution replay (Part 7A)

Part 7A reuses the existing execution-export v1 validator
and batch index. It stages deterministic evidence-only
receipts for riskrt.

It does not modify execution-export v1, the order gateway,
or riskrt.

## Scope and identity

A receipt is restricted to one explicit execution mode,
portfolio, venue (Coinbase spot), and product (BTC-USD).

Only BUY exports accepted by the existing validator are
supported. ETH/SOL remain outside this batch.

Both modes are read-only; SupervisedLive means saved
evidence, not authorization.

The receipt schema is pauli.execution-replay.v1. Its body
hash uses the existing canonical JSON encoding.

Orders are sorted by stable export ID; fills retain their
validated entry-ID order.

Identical exports collapse to one order regardless of file
order or repetition.

Conflicting export IDs, reused client/order/entry identities
and ambiguous reused trade IDs within the scope refuse the
entire batch.

## Financial representation

Exact financial amounts are nonnegative integer strings at
scale 18.

Gross quote is not net cash debit.

Unfilled base is a quantity, not a released reservation.

Reported commission amounts are retained per order/fill.
Denomination remains unknown and no cross-order commission
total is inferred.

Zero-fill terminal orders remain evidence.

## Authority

The receipt is not a persistent deduplication ledger.

Hashes are integrity checks, not signatures.

Account mapping, source provenance, wallet reconciliation,
commission denomination and reservation release must be
established independently before downstream posting can
be authorized.

Reconstructing a receipt does not prove those conditions.

## Offline demo

From the Pauli root:

```bash
bash scripts/coinbase_execution_replay_demo.sh
```

The CLI requires explicit mode, portfolio, product and
receipt path.

Build publishes a new private file without overwriting
another file.

Verify reconstructs canonical bytes from the original
exports and requires exact equality.

An identical input set produces identical receipt bytes
even if duplicate paths are included.

## Resource and publication boundaries

At most 32 source paths and 10,000 unique fills per receipt
are accepted.

Receipt files are limited to 32 MiB.

The Linux publication helper requires a local filesystem
supporting atomic hard links and fsync.

Use a new private directory for receipt artifacts.

Never point the tools at an authoritative runtime journal
or claim directory.

If publication fails after linking, inspect and verify the
existing file; do not remove or overwrite it automatically.

## Next batch

Build riskrt-side intake that independently maps verified
scope and financial evidence, establishes fee denomination
and opening balances, and uses durable consumption
identities.

It must not release a reservation or authorize an order
merely because a staged receipt exists.
