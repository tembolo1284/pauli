"""Independent offline validation of the Pauli execution export contract."""

import hashlib
import json
import re
import stat
from pathlib import Path


SCALE = 10**18

MAX_ATOMS = 2**128 - 1

MAX_BYTES = 8 * 1024 * 1024

MODES = {
    "OfflineOnly",
    "SupervisedLive",
}

HEX = re.compile(
    r"[0-9a-f]{64}\Z"
)

DECIMAL = re.compile(
    r"[0-9]+(?:\.[0-9]{1,18})?\Z"
)

KEYS = {
    "export_id",
    "venue",
    "scope",
    "plan_digest",
    "claim_sha256",
    "completion_sha256",
    "evidence_file_sha256",
    "identity_recovered",
    "terminal_status",
    "side",
    "base_asset",
    "quote_asset",
    "requested_base",
    "limit_price",
    "base_increment",
    "price_increment",
    "executions",
    "totals",
    "execution_reconciled",
    "accounting_posted",
    "trading_authorized",
}


def check(condition, message):
    if not condition:
        raise ValueError(message)


def canonical(value):
    return json.dumps(
        value,
        sort_keys=True,
        separators=(",", ":"),
        ensure_ascii=False,
        allow_nan=False,
    ).encode("utf-8")


def digest(value):
    return hashlib.sha256(
        canonical(value)
    ).hexdigest()


def unique_object(pairs):
    result = {}

    for key, value in pairs:
        check(
            key not in result,
            "duplicate JSON member",
        )

        result[key] = value

    return result


def fields(value, expected):
    check(
        isinstance(value, dict)
        and set(value) == expected,

        "unexpected record fields",
    )


def identifier(text):
    check(
        isinstance(text, str)
        and 0 < len(text) <= 256
        and all(
            33 <= ord(c) <= 126
            for c in text
        ),

        "invalid identifier",
    )


def checksum(value):
    check(
        isinstance(value, str)
        and HEX.fullmatch(value),

        "invalid checksum",
    )


def atoms(text):
    check(
        isinstance(text, str)
        and len(text) <= 64
        and DECIMAL.fullmatch(text),

        "invalid decimal amount",
    )

    whole, _, fraction = text.partition(".")

    n = (
        int(whole) * SCALE
        + int(
            fraction.ljust(18, "0") or "0"
        )
    )

    check(
        n <= MAX_ATOMS,
        "decimal amount overflow",
    )

    return n


def decimal(n):
    check(
        type(n) is int
        and 0 <= n <= MAX_ATOMS,

        "decimal sum overflow",
    )

    return (
        f"{n // SCALE}.{n % SCALE:018d}"
        .rstrip("0")
        .rstrip(".")
    )


def validate(envelope, expected_mode):
    check(
        expected_mode in MODES,
        "explicit mode required",
    )

    fields(
        envelope,
        {
            "schema",
            "body_sha256",
            "body",
        },
    )

    check(
        envelope["schema"] == "pauli.execution-export.v1",

        "wrong schema",
    )

    checksum(
        envelope["body_sha256"]
    )

    body = envelope["body"]

    check(
        digest(body) == envelope["body_sha256"],

        "body checksum mismatch",
    )

    fields(body, KEYS)

    scope = body["scope"]

    fields(
        scope,
        {
            "mode",
            "portfolio_id",
            "product_id",
            "client_order_id",
            "venue_order_id",
        },
    )

    check(
        scope["mode"] == expected_mode,

        "execution mode mismatch",
    )

    for value in scope.values():
        identifier(value)

    check(
        body["venue"] == "coinbase-spot"
        and body["side"] == "BUY",

        "unsupported venue or side",
    )

    check(
        body["base_asset"] in (
            "BTC",
            "ETH",
            "SOL",
        )
        and body["quote_asset"] == "USD"
        and scope["product_id"]
            == body["base_asset"] + "-USD",

        "product mismatch",
    )

    for key in (
        "plan_digest",
        "claim_sha256",
        "completion_sha256",
        "evidence_file_sha256",
    ):
        checksum(body[key])

    check(
        type(body["identity_recovered"]) is bool,

        "invalid recovery flag",
    )

    check(
        body["execution_reconciled"] is True
        and body["accounting_posted"] is False
        and body["trading_authorized"] is False,

        "invalid authority flags",
    )

    check(
        body["terminal_status"] in (
            "FILLED",
            "CANCELLED",
            "EXPIRED",
        ),

        "unsupported terminal status",
    )

    check(
        body["export_id"] == digest([
            "pauli-execution-export-v1",
            expected_mode,
            body["venue"],
            scope["portfolio_id"],
            scope["client_order_id"],
            scope["venue_order_id"],
        ]),

        "export identity mismatch",
    )

    requested = atoms(
        body["requested_base"]
    )

    limit = atoms(
        body["limit_price"]
    )

    base_inc = atoms(
        body["base_increment"]
    )

    price_inc = atoms(
        body["price_increment"]
    )

    check(
        min(
            requested,
            limit,
            base_inc,
            price_inc,
        ) > 0,

        "zero order quantity or units",
    )

    check(
        requested % base_inc == 0
        and limit % price_inc == 0,

        "order grid mismatch",
    )

    rows = body["executions"]

    check(
        isinstance(rows, list)
        and len(rows) <= 10000,

        "invalid execution list",
    )

    entries = set()
    trades = set()

    last = ""

    total_size = 0
    total_gross = 0
    total_commission = 0

    for row in rows:
        fields(
            row,
            {
                "execution_id",
                "entry_id",
                "trade_id",
                "trade_time",
                "base_size",
                "price",
                "gross_quote",
                "commission_reported",
                "commission_currency",
            },
        )

        for key in (
            "entry_id",
            "trade_id",
            "trade_time",
        ):
            identifier(row[key])

        entry = row["entry_id"]
        trade = row["trade_id"]

        check(
            entry not in entries
            and trade not in trades
            and entry > last,

            "repeated or unsorted execution",
        )

        entries.add(entry)
        trades.add(trade)

        last = entry

        check(
            row["execution_id"] == digest([
                "pauli-execution-entry-v1",
                expected_mode,
                body["venue"],
                scope["portfolio_id"],
                scope["venue_order_id"],
                entry,
            ]),

            "execution identity mismatch",
        )

        quantity = atoms(
            row["base_size"]
        )

        price = atoms(
            row["price"]
        )

        gross = atoms(
            row["gross_quote"]
        )

        fee = atoms(
            row["commission_reported"]
        )

        check(
            quantity > 0
            and 0 < price <= limit,

            "invalid execution price or size",
        )

        check(
            quantity % base_inc == 0
            and price % price_inc == 0,

            "fill grid mismatch",
        )

        check(
            quantity * price == gross * SCALE,

            "gross amount disagreement",
        )

        check(
            row["commission_currency"] is None,

            "unsupported fee denomination claim",
        )

        total_size += quantity
        total_gross += gross
        total_commission += fee

    totals = body["totals"]

    fields(
        totals,
        {
            "execution_count",
            "filled_base",
            "gross_quote",
            "commission_reported",
        },
    )

    check(
        type(totals["execution_count"]) is int
        and totals["execution_count"] == len(rows),

        "execution count mismatch",
    )

    check(
        total_size <= requested,

        "order overfilled",
    )

    check(
        body["terminal_status"] != "FILLED"
        or total_size == requested,

        "filled status quantity mismatch",
    )

    check(
        atoms(totals["filled_base"]) == total_size
        and atoms(totals["gross_quote"]) == total_gross
        and atoms(totals["commission_reported"])
            == total_commission,

        "aggregate amount disagreement",
    )

    for n in (
        total_size,
        total_gross,
        total_commission,
    ):
        decimal(n)

    return body


def load(path, expected_mode):
    path = Path(path)

    check(
        stat.S_ISREG(path.lstat().st_mode),

        "regular export file required",
    )

    with path.open("rb") as handle:
        data = handle.read(
            MAX_BYTES + 1
        )

    check(
        len(data) <= MAX_BYTES,

        "export file too large",
    )

    value = json.loads(
        data,
        object_pairs_hook=unique_object,
    )

    return validate(
        value,
        expected_mode,
    )
