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

The original probe values are BTC-USD 40.00 and ETH-USD 50.00. Each tests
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

## Inclusive fee hypothesis (Part 9A.3)

For an inconclusive observation, test_inclusive_fee tests a caller-supplied
whole basis point rate up to the existing planning allowance. It requires
an exact total matching the original probe, a smaller quote with 15 decimal
places after trimming trailing zeros, and an exact proportional commission.
Both estimated base times price and total divided by one plus the rate must
round to the same quote at 15 places. Midpoint ties fail. This model
describes a possible rounding relationship only.

The result is a hypothetical debit for the original principal. It cannot
change the principal, select a rate, issue a probe, or approve a cost.
The original diagnosis, wire allowlist and exact check_cost remain unchanged.
The tests use synthetic sizes and prices. No account data is required.

## Independent adjusted preview (Part 9A.4)

The original probes stay unchanged. An explicit adjusted probe keeps
the BTC-USD 4000 cent or ETH-USD 5000 cent principal and tests a separate
4036 or 5045 cent quote respectively. These are two hypotheses only.
Validate quote units and maximum again. The original 9090 cent combined
funding model remains unchanged.

Require a matching probe, scope and clean response. The returned quote
must equal principal exactly. Total must equal the sent quote and also
principal plus commission exactly. Only the product of estimated base and
average price can receive a separate rounded diagnostic inside half of
10^-15 USD. Reject ties. Neither diagnostic is an approval.

Tests use fictional responses. No automated preview, repricing, submission,
retry or change to risk limits. A new View-only observation requires a
separate decision. Reconcile any future BTC execution before deciding on ETH.

## BTC market buy paper reservation (9C.1)

Run `cargo test --locked --offline -p pauli-submit --test market_drill`.
Use one new private test directory per independent trial. Supply only
fictional data. The paper USD wallet, portfolio and times are test inputs.
The checksums detect inconsistent evidence. They cannot authenticate
it, prevent directory rollback or coordinate different journal copies.

Exercise a USD 40 principal with a USD 40.36 quote under the existing
USD 40.40 funding model. Preserve the USD 25 supervised pilot ceiling.
Require a valid BTC book, single unheld USD wallet, displayed ask depth,
and an estimate inside the spread inclusive. The second observation must
have a distinct preview ID, later wallet and venue clocks, unchanged ask,
cash and product terms, and arrive within five seconds of the first review.
These conservative rehearsal checks do not place a price limit on a market
order. The quote and commission are fixture assumptions, never standing rates.

One consumption retains the full simulated hold. Recovery revalidates the
evidence and parent link. This drill has no riskrt approval, actual reservation,
release, credentials, live claims, venue requests or execution capability.

## BTC portfolio rehearsal (9C.2)

Run `cargo test --locked --offline --manifest-path integrations/riskrt/Cargo.toml --test market_binding`.
Use synthetic frames and one private, intact directory per trial. Pauli
checks the 9C.1 preview. Riskrt summarizes current and hypothetical
portfolio exposure. The adapter enforces enabled policy, exact product
units, matched USD cents rounded down, mark bands and limits, including
unavailable inventory. All configured assets must be present. Input
completeness and independence of marks are caller assertions.

Stress the full 4,036 cent quote at the lower edge of the mark band,
rounding price down and lots up. Value that quantity and existing BTC
at the upper edge rounded up. The 4,040 cent simulated hold is separate.
At a synthetic USD 50,000 mark and 100 bp band this gives 81,536 lots
and 4,118 cents of stressed exposure. These prices and quantities are
scenario inputs only. A market fill may exceed the modeled range.

Reserve and consume use the same no-replace paths and portfolio lease
as 9C.1 with a distinct record schema. Include the risk evidence and
bind the second record to the entire first record. Require a later
snapshot version and second, a fresh replay within both deadlines and
stable policy, inventory and cash. Recover by supplying the original
frames. Missing expected files, altered inputs or an unexpected use
block recovery. The directory alone cannot detect rollback or copying.

This creates no riskrt approval, ledger hold, prepared order, submission
or release. The riskrt SpotOrder contract requires lots and limit ticks.
A quote-only market order needs separate native support before live use.

## BTC quote approval rehearsal (9C.3)

Run the 9C.2 test command with the matching riskrt source and run
`cargo test --locked --offline -p riskrt-crypto --test btc_quote` in riskrt.
The Pauli integration depends on the separate riskrt paper module.
Publish the compatible riskrt version first and recheck both trees together.

The only adapter case is a synthetic BTC-USD market IOC buy with USD 40.00
principal, USD 0.36 commission, USD 40.36 total and a USD 40.40 simulated
hold. The riskrt paper module accepts fees within the modeled buffer.
Pauli requires the exact preview arithmetic. Both implementations must
agree on the hold, stress lots, stressed notional and projected gross.
The independently calculated stress values do not cap the execution price.

Use market_binding::quote with one private directory per trial. The
initial sample and portfolio evidence determine separate approval,
client, proposal and evidence identifiers. These are replay identifiers
only. The adapter checks the supplied approval ID and both observations
before recording a use. The second preview must have a new ID. The
earliest expiry wins, including a five-second exclusive lifetime from
review. All time inputs are simulated. An invalid review writes no use.
If a journal write fails, recover from the original frames before making
any decision. A second use cannot replace a stored use.

Single use is local to an in-memory decision and one intact Pauli journal.
Copies, rollback, deletion and separate directories are outside this model.
The simulated hold remains after use. No shared ledger reservation, live
approval, order, release or venue access is available through this module.
The outer riskrt_approved and trading_authorized fields stay false.

## Durable USD reservation rehearsal (9C.4)

The Unix-only `market_binding::quote::cash` adapter handles one synthetic
BTC market buy per dedicated paper portfolio directory. Run
`cargo test --offline --locked --manifest-path integrations/riskrt/Cargo.toml --test market_binding`.
Use a private local filesystem with exclusive file locking, atomic hard links
and directory sync. All cooperating callers must use one configured parent
and this API. The parent must exist, be trusted and have no group or other
write access. Never use a live directory.

- `reserve(parent, first)` reruns the paired 9C.3 checks. It exclusively
  creates the fixed child `btc-market-cash-v1`. An existing directory,
  including an empty one, blocks another reservation.
- `recover(parent)` loads the saved inputs under the portfolio lease,
  rebuilds the original policy and snapshots, repeats Pauli and riskrt
  checks at the recorded times and compares the entire serialized records
  and checkpoints. No caller-supplied frame or clock reset is needed.
- `consume(parent, &receipt, fresh)` checks the previous receipt and
  requires a new acceptable frame before the original exclusive deadline.
  A consumed hold can never be used again in an intact ledger.
- Retain the latest successful `balance.tip` independently. Use
  `recover_at(parent, tip)` when a known state is required. A mismatch
  requires reconciliation, even if the directory contains a valid older
  history. Ordinary recovery alone cannot detect loss of an entire event
  and its checkpoint together. Do not fall back after a mismatch.

Both events retain the same 4,040 cent hold. A wallet showing 17,537
available cents leaves 13,497 free cents. The 4,036 cent preview total
is already covered by the hold. The second review uses the unchanged
external balance. It does not debit cash twice. The local hold remains
after consumption or expiry. No release or settlement is implemented.

Each event publishes a complete record first and a separate checkpoint
second. A process exiting after both writes leaves replayable evidence.
An incomplete pair, unexpected file, unsafe link or conflicting replay
blocks progress. Preserve the entire directory after any I/O failure.
Never remove a file to clear a refusal. Do not repeat an uncertain use.

This isolated paper ledger does not update the shared riskrt execution
ledger. The earlier trial APIs and other directories do not consult it.
The location binding detects simple moves or copies. It cannot coordinate
different hosts or protect against restoring both the journal and its
external checkpoint together. The checksums detect inconsistency and do
not authenticate evidence. All cash and clocks are synthetic. There is
no Coinbase access, order preparation or trading authority in this API.

## Synthetic BTC settlement (9C.5)

Use quote::cash::reconcile on one consumed paper hold. Supply the independently
retained use tip. Inspect is read-only. Missing terminal evidence keeps all USD
reserved. Record accepts a synthetic, terminal BTC-USD buy report. Only a
verified report with matching wallet deltas releases unused cents. Repeating
identical evidence verifies the same record. Conflicting evidence fails.
After settlement the old cash recovery API refuses this directory.

Fills use BTC satoshis, USD cent price ticks and whole USD cent fees. The
aggregate principal must be exact to the cent. This deliberately narrow
fixture cannot represent general venue fills. No expiry releases funds.
Keep the returned outcome tip separately and require RecoverAt after restart
when that tip is known. Losing both final files requires this external check
to detect rollback. Preserve incomplete evidence for reconciliation.
There is no venue access, shared riskrt ledger update or order authority.
