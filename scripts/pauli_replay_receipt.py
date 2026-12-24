"""Build deterministic evidence-only receipts from original export files."""

from pauli_execution_export import (
    canonical,
    check,
    digest,
    load,
)

from pauli_execution_export_index import summarize

from pauli_replay_model import (
    atom_string,
    normalize_order,
)


SCHEMA = "pauli.execution-replay.v1"

MAX_EXPORTS = 32

MAX_FILLS = 10_000

MAX_RECEIPT_BYTES = 32 * 1024 * 1024


def build_receipt(scope, paths):
    check(
        0 < len(paths) <= MAX_EXPORTS,
        "invalid export count",
    )

    unique = {}

    fills = 0

    trades = set()

    for path in paths:
        body = load(path, scope.mode)

        scope.require(body)

        export_id = body["export_id"]

        if export_id in unique:
            check(
                digest(unique[export_id]) == digest(body),
                "conflicting export identity",
            )
            continue

        fills += len(body["executions"])

        check(
            fills <= MAX_FILLS,
            "too many replay fills",
        )

        # A reused trade within the same portfolio/product
        # is ambiguous. Refuse it rather than silently
        # discarding another execution.

        for row in body["executions"]:
            check(
                row["trade_id"] not in trades,
                "reused trade identity",
            )

            trades.add(row["trade_id"])

        unique[export_id] = body

    ordered = [
        unique[key]
        for key in sorted(unique)
    ]

    summary = summarize(
        ordered,
        scope.mode,
    )

    check(
        len(summary["groups"]) == 1,
        "invalid replay grouping",
    )

    group = summary["groups"][0]

    body = {
        "scope": {
            "mode": scope.mode,
            "venue": "coinbase-spot",
            "portfolio_id": scope.portfolio_id,
            "product_id": scope.product_id,
        },
        "amount_scale": 18,
        "orders": [
            normalize_order(order)
            for order in ordered
        ],
        "totals": {
            "order_count": len(ordered),
            "execution_count": fills,
            "filled_base_atoms": atom_string(
                group["filled_base"]
            ),
            "gross_quote_atoms": atom_string(
                group["gross_quote"]
            ),
        },
        "source_provenance_verified": False,
        "account_mapping_verified": False,
        "fee_denomination_verified": False,
        "wallet_reconciled": False,
        "accounting_posted": False,
        "reservation_released": False,
        "trading_authorized": False,
    }

    return {
        "schema": SCHEMA,
        "body_sha256": digest(body),
        "body": body,
    }


def receipt_bytes(scope, paths):
    data = canonical(
        build_receipt(scope, paths)
    ) + b"\n"

    check(
        len(data) <= MAX_RECEIPT_BYTES,
        "receipt too large",
    )

    return data


def verify_receipt(data, scope, paths):
    check(
        data == receipt_bytes(scope, paths),
        "receipt differs from reconstructed export evidence",
    )
