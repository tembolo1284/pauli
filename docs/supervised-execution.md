# Supervised execution

See [Operations](operations.md), [Persistence](persistence.md) and
[Post-trade](pilot-posttrade.md). The first real lifecycle remains unverified.

## Order and clock

A budget approval binds the exact plan digest and integer USD cents.
The first pilot targets one BTC-USD post-only GTC limit buy with a
25.00 USD modeled cap. The budget API also supports ETH-USD.
Round limit notional up to cents, then add a 1% reserve rounded up
to cents. Check the preview total independently against the cap.
Preview commission cannot exceed 1% of exact notional. Available USD
must cover both the reserve-inclusive cost and the preview total.
Actual fees still need terminal verification.

Expiry is the earlier of plan creation plus 30 seconds and evidence
recording plus 60 seconds. Rehearsal timing on stderr measures admission,
snapshot and preview, final checks and remaining review time. It excludes
operator input and the full live sequence. Never extend an expired plan.

Both paths check book age up to 5 seconds, request duration up to 10
seconds, future skew up to 2 seconds, spread up to 100 basis points,
tick alignment, historical units, price at or below bid and account
snapshot age up to 15 seconds. A failed check stops execution.

## Three-round timing probe

After the usual key check and funded rehearsal, run the probe separately.

    python3 scripts/coinbase_pilot_timing.py --measure-only

The wrapper builds both examples before collecting a fresh BTC-USD
preview with a 25.00 USD cap. It retains preview.json and, on success,
timing.json in a new artifacts/coinbase-pilot-timing/run-* directory.

The probe holds the portfolio lease and uses View-only credentials.
It performs one initial permission and history check and three rounds
of venue validation on the same payload. Each round repeats local
admission, permissions, history, account and product collection, preview,
cash checks and book checks. A failure stops the sequence. The in-memory
budget approval is OfflineOnly. No order claim or send marker is created.

The measured total includes setup, three rounds and final admission.
Remaining time uses the greater of monotonic and wall-clock elapsed time.
The probe excludes initial preview generation, operator interaction,
trading-key behavior, claim and marker synchronization and submission.
A passing result cannot predict execution latency or authorize a trade.

## Budgeted restart drill

Run from the repository root without credentials.

    python3 scripts/coinbase_pilot_drill.py --offline

Each run creates isolated fictional state under
artifacts/coinbase-pilot-drill/run-*. It uses a synthetic clock,
OfflineOnly approvals, simulated transports and a 2500-cent cap.
Never copy these records into live state.

Six workers exit with code 86 at specific boundaries. Three other
workers return normally after a timeout, a decline or full completion.
The parent checks every saved state and rejects reuse of each claim.

| Case | Expected recovery |
| --- | --- |
| claim | Claim without a marker stays blocked. |
| marker | Marker without positive history stays blocked. |
| lost-reply | Match history and lookup before settlement. |
| timeout | Resolve identity while preserving uncertainty. |
| decline | Preserve the decline and block for manual review. |
| accepted | Load the accepted order and reconcile. |
| cancel | Preserve intent without a reply and reject repeat cancellation. |
| checkpoint | Recover the published terminal data and record completion. |
| complete | Verify existing completion without rewriting it. |

For six completed cases, two fresh verifier processes must agree
byte for byte. Fictional venue evidence shows two fills totaling
0.01 BTC, a cancelled remainder and 12.37795 USD including fees.
Some cases observe cancellation without a local cancel request.
A cancellation acknowledgment alone never establishes settlement.

The wrapper saves one report per completion and writes summary.json
last. A pass covers process interruption and local replay. Power loss,
live venue behavior, wallet reconciliation and production riskrt
authorization remain outside this drill.

## Locate an attempt offline

If submission output was lost, use the exact original approval path.

    cargo run --offline --locked -p pauli-submit --example pilot_locate -- "$APPROVAL_FILE"

The lookup validates the historical approval, takes the portfolio lease
and checks the full approval against the saved claim, including the cap.
It can inspect expired approvals without renewing them. Success identifies
the attempt only. Use the printed attempt path with the post-trade guide.
A missing or mismatched claim is inconclusive. Never resend on that basis.

## Transport and recovery

The trading module separates credentials, Ed25519 signing, restricted
endpoints, permissions, HTTP sessions, history and order operations.
TradingSession uses HTTPS, bounded messages, 5-second connect and
15-second request timeouts, no redirects and no automatic retries.
Keep keys, tokens and raw responses out of errors. History checks
reject incomplete scans, duplicate identities, authentication barriers
and unknown or working statuses. They cover only visible venue history.

The pilot CLI pins state to the checkout used at build time. The budgeted
library API accepts independent existing directories. Keep the filesystem
trusted and stable. Path checks cannot prevent concurrent replacement.
The lease coordinates cooperating processes only.

Live validation runs before claiming, after claiming and after the durable
send marker. Each phase checks local state, trading permissions, portfolio,
history, product, balances, preview and market. The CLI flushes the claim
path before the marker. Failed reporting can leave a blocking claim.
A marker alone cannot prove transmission. Preserve the observed response
if outcome storage fails. Never retry an ambiguous submission.

Operator confirmation is a local audit record. The separate riskrt
integration accepts offline simulations only.

## Offline validation

Run from the repository root with the sibling Planck dependency available.

    cargo fmt --all -- --check
    cargo check --offline --workspace --all-targets --locked
    cargo test --offline --workspace --locked
    cargo clippy --offline --workspace --all-targets --locked -- -D warnings
    cargo check --offline -p pauli-submit --features live-trading --all-targets --locked
    cargo test --offline -p pauli-submit --features live-trading --locked
    cargo clippy --offline -p pauli-submit --features live-trading --all-targets --locked -- -D warnings
    python3 -m unittest discover -s scripts/tests
    bash scripts/coinbase_pilot_posttrade_demo.sh
    python3 scripts/coinbase_pilot_drill.py --offline

The demo uses fictional state. Cargo offline mode controls dependency
access only. Live examples can still reach Coinbase.
