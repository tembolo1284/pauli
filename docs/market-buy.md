# Market buys in USD (Part 9A.1)

Run `cargo run --offline --locked -p pauli-intent --example market_buy -- --offline`.
This uses fictional BTC and ETH books. The USD quote increment is supplied
independently of the price tick. The purchase target excludes fees.

| Product | Principal | Modeled fee allowance | Modeled debit |
|---|---:|---:|---:|
| BTC-USD | $40.00 | $0.40 | $40.40 |
| ETH-USD | $50.00 | $0.50 | $50.50 |

The policy rounds each 100 bp allowance up to cents before summing. It
requires the full $90.90 in one available USD balance for this example.
USDC contributes nothing. The existing offline maximum applies to each
principal. The fee buffer is a planning assumption. The cost check rejects
fees above the exact rate even if cent rounding would hide the excess.

This produces no limit price, base quantity, venue payload or authority.
An eventual adapter must independently establish order eligibility,
quote units, fee treatment and a fresh USD balance. Never map principal
directly to quote_size on an assumption about fees. A market order may
partially fill. Reconcile BTC before a separate ETH decision. Never auto-retry.

## Market preview diagnostics (Part 9A.2)

The only probe values are BTC-USD 40.00 and ETH-USD 50.00. Each tests
a quote-size hypothesis. No conversion to a submit request exists.
The View-only transport checks the CDP portfolio separately and sends
only the product, BUY side and market_market_ioc with quote_size.
Do not use the probe with legacy credentials.

Compute gross as estimated base size times estimated average fill price.
For positive fees and exact agreement of gross plus commission with total:

- FeeAdded means gross and returned quote both match the target. Apply
  the existing fee ceiling to that arithmetic.
- FeeIncluded means the total matches the target, leaving a smaller
  purchase. The response quote must match either the gross or the total.

Zero fees, rounding differences and other ambiguous relationships are
inconclusive. Malformed or flagged responses fail. These patterns cannot
verify commission currency, final fills or affordability. Neither a fixture
nor a View-only preview grants trading authority. Do not gross up or retry.

Run the synthetic checks with
`cargo test --offline --locked -p pauli-intent --test market_buy`.
No live mode is invoked by the tests.
