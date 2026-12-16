# Execution preflight

## Purpose

Preflight compares an approved intent with supplied product,
permission and balance snapshots.

Current support is limited to base-sized GTC spot buys.

## Checks

- Approval matches the intent and has not expired.
- Configured quantity and limit-price notional caps pass.
- Product, permission and balance observations are recent.
- Product identity and numeric increments match the intent.
- Product status and restrictions permit the supported order.
- Portfolio scope matches.
- Base quantity and quote notional satisfy supplied bounds.
- Available quote balance covers limit-price notional plus a buffer.

Held funds are not added to available funds.

Multiple quote-balance records are rejected until an explicit
aggregation policy is implemented.

## Exact arithmetic

Amounts remain fixed decimals.

Signs, scientific notation and unsupported precision are rejected.

Arithmetic overflow fails preparation.

The fee buffer is calculated exactly. It is a configured allowance,
not a verified destination fee estimate.

## Permission interpretation

A View-only key may pass offline snapshot checks.

The assessment reports whether Trade permission is available.

Passing snapshot checks does not authorize submission.

Transfer permission is rejected by the initial execution policy.

## Evidence boundary

The context is caller-supplied data.

Deserialization does not establish authenticated provenance or prove
that observations came from the same account.

The next integration stage must collect evidence from Coinbase,
validate portfolio scope and retain observation timestamps.

## Remaining work

- Authenticated context collection.
- Current fee schedule interpretation.
- Balance reservations and concurrent order accounting.
- Authenticated riskrt approval.
- Approval consumption, revocation and replay protection.
- Final checks immediately before submission.
- Sell-side fee and reservation policy.
- Coordinated multi-leg execution.

## Documentation direction

This guide will eventually become part of a consolidated execution
guide alongside intent, approval, submission and recovery behavior.
