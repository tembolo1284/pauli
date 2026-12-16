# Supervised execution

## Current scope

The supervised workflow freezes an order from preview evidence,
records operator confirmation and persists a one-send claim.

Execution orchestration supports an injected transport.

No live trading HTTP transport is implemented yet.

## Plans and approvals

Plans bind source evidence, mode, timestamps, payload and digest.

Operator confirmation must match the exact digest.

Operator labels and confirmations are local audit records under the
local operator's trust boundary. They are not cryptographic identity
authentication or a riskrt decision.

OfflineOnly plans cannot use a Live transport.

## Final checks

SnapshotValidator checks:

- Approval validity.
- Observation freshness.
- Portfolio and permission scope.
- Current product restrictions.
- Quantity and price alignment.
- Product quantity and notional bounds.
- Pilot notional bounds.
- Passive buy pricing.
- Available USD including a configured buffer.

Live mode additionally requires Trade permission.

The buffer is not a verified fee schedule.

The future live adapter must authenticate observations and serialize
account-level execution or reservations.

## Execution sequence

1. Consume an existing send permit.
2. Check plan and transport modes.
3. Validate current observations.
4. Synchronize the send-start marker.
5. Recheck approval expiry and observation freshness.
6. Invoke the transport once.
7. Classify its response.
8. Persist the outcome.

The transport must not automatically retry submission requests.

## Durable files

An attempt can have:

- Claim file.
- Send-start file.
- Outcome file.

Each file is created without overwriting an existing path.

Claims are never automatically removed.

A send-start marker means transmission may have been attempted.
Its existence does not establish that the destination accepted an order.

## Outcomes

An accepted response is retained in ExecutionReceipt even when outcome
persistence fails.

Callers must inspect both disposition and outcome_record.

A timeout, invalid response or missing outcome requires destination
reconciliation.

A declined request retains the claim.

NotSentThisRun describes only the current orchestration invocation.
It does not grant retry permission or establish complete historical
absence at the destination.

## Interrupted-attempt inspection

Inspect only quiescent attempt files.

Inspection validates the approval at historical claim time, so an old
expired plan can still be investigated.

ClaimOnly and SendStartedOutcomeMissing do not authorize another send.

Malformed or inconsistent files fail inspection.

## Remaining work

- Live trading-key transport.
- Authenticated final snapshot collection with that key.
- Account-level serialization and reservation policy.
- Verified fee assumptions.
- Durable destination mapping and lifecycle integration.
- Cancellation and supervised pilot reconciliation.
- Write and synchronization fault injection beyond filesystem
  obstruction tests.

## Documentation direction

This guide will become the main execution guide when related smaller
documents are consolidated.
