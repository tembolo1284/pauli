# Coinbase history observation

## Purpose

The read-only history integration fetches orders and fills for one
product and summarizes the records visible to the API key.

It does not submit or cancel orders.

It does not update the local execution journal.

## Authentication

Credentials are loaded from the explicitly selected dotenv file.

The current development filename is .env_dev.

View permission must be enabled. Trade and Transfer must be disabled.

Each HTTP request receives a freshly signed token.

## Scope

Order requests filter by product ID and SPOT product type.

Fill requests filter by product ID.

Returned product IDs are validated before the report is accepted.

The result contains only history exposed by these endpoints and visible
to the key. It must not be described as the user's complete lifetime
transaction history.

## Pagination

Orders use has_next and cursor.

Fills use cursor without a has_next field.

A missing continuation cursor, cursor cycle, excessive response,
excessive record count or page-limit exhaustion fails the operation.

The maximum is 100 pages and 10000 observations per endpoint.

No partial report is returned after a pagination error.

Additional authentication requirements are reported as errors.

## Duplicate handling

Orders are indexed by destination order_id.

Fills are indexed by entry_id.

Repeated records with identical selected fields are deduplicated.
Changed selected fields for the same identifier fail the report.

This is a strict observation consistency check. An order can legitimately
change while pagination is in progress, so a conflict does not by itself
mean destination corruption.

Unknown response fields are neither retained nor compared.

## Numeric handling

Prices, sizes, cumulative filled sizes and commissions remain strings.

No floating-point conversion occurs.

A fill with size_in_quote=true is not a base-quantity execution.
It must not be passed directly to pauli-core as an incremental lot fill.

Normalization requires exact instrument conversion, fee interpretation
and explicit support for the destination's execution semantics.

## Interpretation

A fill without a returned order is an observation requiring inspection.

It can result from differing endpoint history coverage or changes
during the scans. It does not automatically establish a missing local
order or an execution-accounting error.

The example prints counts and statuses rather than order identifiers,
trade amounts or account identifiers.

## Reconciliation work still required

The two scans do not form an atomic snapshot.

Restart reconciliation must additionally provide:

- Durable account and destination identity.
- Persistent client-to-destination order mapping.
- Targeted lookup of pending or uncertain orders.
- Stable execution identity mapping.
- Exact conversion into internal quantities and prices.
- Repeated observations or streaming coordination during recovery.
- Journaled reconciliation decisions.
- Balance and position accounting, including fees.
- A defined policy before allowing new submissions.

A successful history report does not authorize live trading.
