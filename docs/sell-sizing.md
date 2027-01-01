# Sizing independent USD spot sells offline (9B.1)

Run `cargo test --offline --locked -p pauli-intent --test sell_sizing -- --nocapture --test-threads=1`.
Each example starts with a fresh synthetic observation. Market and passive
sizes are alternatives. A second sale needs a new check of settled, free
inventory after the first has been reconciled. Exclude staked units,
holds, reservations and unconfirmed fills. The caller supplies inventory
and must account for these exclusions. Sizing cannot reserve inventory.

For post-only GTC use the best ask as the proposed limit. For native market
IOC use the best bid as a reference and refuse quantities larger than the
displayed bid. There is no price floor in that estimate. The separate
marketable limit IOC policy still requires a floor.

Divide gross USD before fees by the reference value of one lot and round
down. Round the USD minimum up to whole lots and enforce the larger of
that count and the base minimum. A target exactly at the USD minimum can
therefore fail. Never resize to fit the wallet or book. Use the existing
offline USD input bound, without any buy fee deduction. Check the target
against the quote maximum and the resulting size against the base maximum.

The examples use fictional prices, grids and balances. Market proceeds,
fees and fills remain unknown. No order, preview or approval is produced.

## Ten-dollar sell preview diagnostics (9B.2)

`SpotPlanning::sell_diagnostic` repeats sizing with a $10 gross target.
It accepts BTC-USD or ETH-USD. A native market IOC sends only base size
inside its configuration. A post-only GTC also sends the observed ask
and post_only=true. The portfolio stays local and the View-only client
rechecks its scope before preview. Neither route creates an order ID.

Inspect each response against its originating probe. Require a clean,
full-size estimate and the exact ask for post-only. Calculate gross
from returned base and average price. The 100 bp fee allowance is a
diagnostic ceiling. Fixtures use invented commissions.

Report a possible net only when the quote equals gross and the positive
commission plus order_total equals gross exactly. A total equal to gross
or inconclusive arithmetic produces no net. Never infer fee currency,
fills or sellable inventory from this result. A live observation requires
separate permission and fresh wallet, scope and market checks.
