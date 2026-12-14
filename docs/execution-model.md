# Execution model

## Scope

Pauli currently maintains validated requests and in-memory order state.

It does not submit orders, persist records, check account balances,
calculate positions or authorize trading.

The first external adapter is intended for crypto spot. The core types
remain independent of a specific asset class or destination.

## Ownership

OrderManager is owned by one event-processing loop.

External tasks will send commands and normalized destination events to
that loop. They must not independently mutate order state.

Each manager currently represents one account and destination namespace.

## Registration and identifiers

Registration creates an order in Created status.

Registration does not submit an order or establish risk approval.

A repeated client order identifier is rejected, including when the
original order is complete.

Completed orders remain retained. Reaching the configured order
capacity rejects further registration.

Capacity limits retained orders, not execution records. A later
retention design must preserve duplicate detection and recovery
guarantees before records can be removed.

## Submission uncertainty

The intended submission sequence is:

1. Validate the request and execution constraints.
2. Obtain and validate the applicable risk approval.
3. Persist the order and submission intent.
4. Mark submission as started.
5. Send the destination request.
6. Persist and apply normalized destination responses.

The current implementation supplies only in-memory lifecycle behavior.

If a request times out, the destination might already have accepted it.
SubmissionUnknown represents that uncertainty.

Do not generate a fresh order identifier or automatically resend an
unresolved submission.

A future adapter must resolve uncertainty using the destination's
lookup, execution history and reconciliation facilities.

## Executions

Fill quantity is incremental.

The execution identifier must remain stable across repeated delivery,
reconnection and reconciliation.

An identical repeated execution is ignored.

A repeated identifier with different execution data is an error.

An execution that exceeds the order's unfilled quantity is rejected
without changing state.

A fill routed to the wrong order is rejected.

These guarantees currently apply only within the lifetime of the
in-memory state.

Trade corrections, execution busts and order replacement are not yet
supported.

## Cancellation

CancelRequested means the gateway intends to request cancellation.
It does not establish that the destination accepted the cancellation.

A rejected cancellation returns the order to Working or
PartiallyFilled.

CancelConfirmed closes the unfilled remainder.

An earlier execution may arrive after cancellation confirmation.
The lifecycle accepts that execution and updates filled quantity.

A fully executed order remains Filled when a cancellation confirmation
arrives afterward.

Unfilled quantity on a cancelled order is not working quantity.

## Crypto units

Quantity uses integer lots.

Price uses integer ticks of quote currency per base asset unit.

For illustration:

| Field | Example |
| --- | --- |
| Instrument | CRYPTO:SPOT:BTC:USD |
| Base asset | BTC |
| Quote asset | USD |
| Quantity lot | 0.000001 BTC |
| Price tick | 0.01 USD per BTC |
| Quantity of 1000 lots | 0.001 BTC |
| Price of 9000000 ticks | 90000 USD per BTC |

These values are examples, not destination specifications.

Instrument metadata must define exact decimal increments, minimum
order sizes, minimum notional, supported instructions and destination
identifiers.

Adapters must use exact decimal or checked integer arithmetic when
converting quantities and prices.

Unsupported precision must be rejected rather than silently rounded.

## Before live connectivity

Further implementation must provide:

- Durable records and deterministic replay.
- Account and destination identity.
- Instrument metadata and exact numeric conversion.
- Explicit risk approval and execution limits.
- Adapter capability validation.
- Order, execution and account reconciliation.
- Balance reservation and fee accounting.
- Connection health and stale-data handling.
- Operator controls and a tested kill switch.

The offline example exercises local lifecycle events only. It is not
a broker sandbox or a market simulator.
