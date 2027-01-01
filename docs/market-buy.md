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
