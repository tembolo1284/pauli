# Cumulative execution reconciliation

## Purpose

Compare the local execution total after a recovery preview with the
destination order's reported cumulative filled quantity.

This is separate from checkpoint integrity.

## Inputs

The check requires:

- Exact instrument metadata.
- A local tracked order.
- A normalized execution plan bound to a destination order ID.
- A destination order observation.

The caller must establish that the destination filled_size is measured
in base units for the relevant product and order type.

## Identity

The destination order ID, client order ID, product and side must match.

A mismatch returns an error.

The execution plan must belong to the supplied local order.

## Quantities

Destination cumulative quantity is converted into exact internal lots.

Zero is permitted.

Negative values, scientific notation, fractional lots and quantities
above the local order size are rejected.

The comparison includes executions already present in the tracked
order. Repeated executions are deduplicated by the lifecycle preview.

| Result | Meaning |
| --- | --- |
| Equal | Recovered and destination cumulative quantities agree |
| MissingExecutions | Destination reports more quantity than recovered |
| LocalAhead | Local recovered quantity exceeds the destination report |

Neither mismatch automatically establishes which observation is wrong.

The report and execution history may have been captured at different
times.

## Status checks

FILLED must report the complete local order quantity.

OPEN, CANCELLED and EXPIRED are considered consistent with this
initial policy only when cumulative quantity is below full size.

FAILED with zero cumulative quantity is considered consistent.

Other statuses remain unresolved.

These are conservative observation checks. A conflict requires further
investigation rather than automatic lifecycle mutation.

## Consistency scope

is_consistent requires quantity equality and selected status consistency.

It does not establish:

- Authenticated account identity.
- Original order configuration agreement.
- Complete fee accounting.
- Correct account balances.
- Current destination state.
- Permission to resume trading.

No journal records are written by this check.

## Checkpoint auditing

The checkpoint audit first verifies checkpoint integrity.

It then independently compares the reconstructed executions with a
supplied destination order report.

The destination report is supplied evidence. The offline audit does
not fetch or authenticate it.

Keep the checkpoint quiescent throughout the audit.

An inconsistent report causes the audit example to exit with an error.
