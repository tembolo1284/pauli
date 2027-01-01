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
