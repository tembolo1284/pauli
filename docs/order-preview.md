# Order preview

## Purpose

Order preview asks Coinbase to evaluate a proposed order.

It does not create an order or reserve funds.

The only POST endpoint exposed by ReadOnlyClient is:

    /api/v3/brokerage/orders/preview

## Permissions

The preview endpoint uses View permission.

The current client continues to reject keys with Trade or Transfer
permission.

Before preview, the client verifies that the key's portfolio matches
the payload portfolio.

## Request shape

The supported preview is a base-sized GTC limit order.

The request retains:

- Product.
- Side.
- Portfolio.
- Base quantity.
- Limit price.
- Post-only behavior.

The source client order ID is validated and removed from the preview
request.

Unknown payload fields and unsupported configurations are rejected.

## Local preflight

Insufficient quote balance produces a structured rejection containing
the required and available amounts.

Malformed evidence and other failed checks remain errors.

The existing check_preflight function remains available as a wrapper
for callers expecting an error on rejection.

## Optional venue simulation

Without --venue-preview, the example performs local preflight only.

With --venue-preview, a valid proposed payload can be simulated even
after a local insufficient-balance rejection.

That simulation does not override the local rejection.

Other failed local checks stop the example before preview.

## Response handling

Explicit error and warning arrays are required.

Unknown codes remain visible as strings.

A clean preview requires empty error and warning arrays and a nonempty
preview ID.

A clean preview is not trading authorization.

Commission and order totals are retained as destination estimates.
They are not yet used to replace the configured fee-buffer policy.

## Remaining work

Preview results still need durable intent binding, freshness policy
and comparison against approved economics before a submission path
can use them.

Real riskrt authentication, balance reservations and order creation
remain separate work.
