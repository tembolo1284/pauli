# Desk Observation

A view-only account observation that a display such as
ferrumdesk can read.

It is a display aid. It is not evidence, not a reservation,
not an accounting posting and not permission to trade.

## 1. Authority

The live action uses the existing `ReadOnlyClient` and its
`collect_snapshot` read. It requests key permissions, public
product rules and account balances.

With `--history` it also requests the order and fill
history of the named products, through the same client.

A key with Trade or Transfer permission is refused.

No preview, submission, cancellation or transfer is
requested. No claim, approval or portfolio lease is created
or read.

## 2. Interface

From the repository root:

    cargo run --offline --locked \
        -p pauli-submit \
        --example desk_observation -- \
        live .env_dev "$HOME/desk-snapshots/live" --watch 15

`--watch` repeats the observation and must be at least 10
seconds. Without it one observation is taken. `--marks` is
described in section 7 and `--history` in section 8.

The credential file must be a regular file with permissions
400 or 600. It is checked before it is opened.

Offline actions need no credentials and no network:

    cargo run --offline --locked \
        -p pauli-submit \
        --example desk_observation -- \
        fixture /tmp/desk-fixture

    cargo run --offline --locked \
        -p pauli-submit \
        --example desk_observation -- \
        verify /tmp/desk-fixture/pauli/coinbase-accounts.json

The fixture is fictional. It is not Coinbase data.

## 3. Snapshot Directory

The tool writes two files:

| Path | Contents |
|------|----------|
| `DESK_SNAPSHOT` | `ferrumdesk-snapshot-v1 live`, or `paper` for the fixture |
| `pauli/coinbase-accounts.json` | The latest observation |

The directory must be new, empty, or already marked for the
same environment. A fixture directory can never become a live
one. Keep it outside the repository, or under an ignored
path.

Directories are created with mode 700 and files with mode
600.

The observation file is replaced on every observation. It is
written beside its destination, synchronized and renamed, so
a reader never sees a partial file. This is deliberate and is
the one place Pauli replaces a file. Claims, checkpoints and
exports are never replaced.

On a failed observation the previous file is left in place
and grows stale. A single observation then exits with an
error.

A watch does not stop. It prints each failure with its time,
its count in a row and the reason, and tries again. After
five failures in a row it waits at least 60 seconds between
attempts. The first success prints a recovery line and the
watch returns to its interval. A closed laptop, a network
drop or a venue outage therefore ends in a stale display,
not in a stopped watcher.

## 4. Schema Version 1

The envelope contains the schema identifier
`pauli.desk-observation.v1`, a SHA-256 of the body, and the
body. The hash covers compact sorted-key JSON, as in the
execution export.

The body contains:

- `environment`: `live` or `fixture`.
- Venue and key scope.
- Portfolio hash.
- Observation start and end in Unix milliseconds.
- Account counts: observed, zero balance, inactive.
- Unreadable accounts, each with a reason. One that is not
  ready also carries its amounts, as described below.
- The cash currency, currently USD.
- Cash rows and position rows.
- `accounting_posted` and `trading_authorized`, both false.

Each row contains the currency, an account hash, and the
available, held and total amounts.

Available and held are the venue's decimal text, unchanged.
Total is their exact sum at 18 decimal places. No
floating-point numbers occur.

Accounts with a zero total and inactive accounts are counted
but not listed. That includes an account the venue marks not
ready, as long as it reads as empty.

An account is listed as unreadable when its amounts are not
plain decimals of at most 18 places, or when it is not ready
and holds anything. It is never a cash or position row. It
does not hide the other rows.

An unreadable entry contains the currency, an account hash
and a reason. An account that is not ready and holds anything
has the reason `account is not ready` and also carries
`available`, `held` and `total`, by the same rules as a row.
The three are given together or not at all. They let a
display show the wallet flagged instead of hiding it. They
are the venue's figures for a wallet it does not let trade,
so a reader must keep them out of any position or risk
number. An account whose amounts cannot be read carries none.

Raw account and portfolio identifiers never appear. Only
their SHA-256 hashes do.

## 5. What It Does Not Establish

- Reconciled orders or fills. Those remain with claims,
  checkpoints and the execution export. Section 8 describes
  an optional display of the venue's own history.
- Prices, values or P&L.
- That the balances are still current. The observation is
  sequential, not atomic, and ages from its end time.
- Provenance. The checksum detects corruption, not an
  attacker able to rewrite the file.
- Any riskrt reservation or approval.

## 6. Offline Verification

    cargo test --offline --locked \
        -p pauli-submit \
        --example desk_observation

The tests contact no venue and load no credentials. The live
action is covered only up to its refusal of an unsafe
credential file.

## 7. Marks

Marks are optional and off by default. Add a product list to
the live action to publish them:

    cargo run --offline --locked \
        -p pauli-submit \
        --example desk_observation -- \
        live .env_dev "$HOME/desk-snapshots/live" --watch 15 \
        --marks BTC-USD,ETH-USD,SOL-USD

Each product must be quoted in USD. At most 16 are accepted.

The read is the venue's public top of book. It uses no key and
reads no account. It is a second file,
`pauli/coinbase-marks.json`, replaced on every observation
like the balances file.

The envelope has the schema identifier `pauli.desk-marks.v1`.
The body contains the environment, venue, source, quote
currency, observation start and end, mark rows, unavailable
products, and `accounting_posted` and `trading_authorized`,
both false.

Each mark row contains the product, the bid and ask as the
venue's decimal text, the venue's book time, and the local
request and receipt times, all in Unix milliseconds. Sizes are
not published.

A product whose book cannot be read, is crossed, or has an
invalid price or clock is listed as unavailable with a reason.
It does not hide the other products. A failed marks read is
reported and never stops the balance observation.

A mark is a reference price for display and risk inputs. It is
not an execution price. Which of the three clocks decides
freshness is the reader's decision, not Pauli's.

Turn marks on only when the display reads them. A ferrumdesk
that does not know this file lists it as unreadable.

The fictional fixture adds marks on request:

    cargo run --offline --locked \
        -p pauli-submit \
        --example desk_observation -- \
        fixture /tmp/desk-fixture --marks

## 8. History

Open orders and recent fills are optional and off by default.
Add a product list to the live action to publish them:

    cargo run --offline --locked \
        -p pauli-submit \
        --example desk_observation -- \
        live .env_dev "$HOME/desk-snapshots/live" --watch 15 \
        --history BTC-USD,ETH-USD,SOL-USD

Each product must be quoted in USD. At most 8 are accepted.

The read is the existing `ReadOnlyClient::history` read, once
per product, with the same View-only key as the balances. It
requests no preview, submission or cancellation. It follows a
successful balance observation in the same cycle and carries
that observation's portfolio hash. When the balances could
not be read, history is skipped for that cycle.

It is a third file, `pauli/coinbase-history.json`, replaced
on every observation like the other two.

The envelope has the schema identifier
`pauli.desk-history.v1`. The body contains the environment,
venue, key scope, portfolio hash, observation start and end,
the start of the fill window, product rows, open order rows,
fill rows, unavailable products, and `accounting_posted` and
`trading_authorized`, both false.

Each product row counts the orders and fills the venue
returned and how many of them are listed.

An order is listed as open unless its status is `FILLED`,
`CANCELLED`, `EXPIRED` or `FAILED`. A status this tool does
not know is therefore listed, never hidden. Each open order
row contains the product, an order hash, a client order hash
when the venue gave one, the side, the status and the filled
size. The venue's history read used here returns no order
price, size or time, so none is published.

Fills are listed when their trade time is within the last 7
days, at most the 100 most recent per product. Older fills
are counted, not listed. Each fill row contains the product,
a fill hash, the order hash, the side, the price, size and
commission as the venue's decimal text, the venue's trade
time, and that time in Unix milliseconds. `size` is in quote
currency when `size_in_quote` is true. No base amount, value
or fee currency is derived.

A product whose history cannot be read, or that holds a row
this tool cannot read, is listed as unavailable with a
reason. It does not hide the other products. A failed history
read is reported and never stops the balance observation.

Raw order, fill and portfolio identifiers never appear. Only
their SHA-256 hashes do.

The rows are the venue's own history at the time of reading.
The reads are paginated, not atomic, and are not reconciled
against Pauli's journals. They are a display aid, not
execution evidence and not an accounting input.

The fictional fixture adds history on request:

    cargo run --offline --locked \
        -p pauli-submit \
        --example desk_observation -- \
        fixture /tmp/desk-fixture --history
