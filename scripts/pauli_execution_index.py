"""Read-only deduplication for a proposed execution handoff batch."""

from pauli_execution_export import (
    atoms,
    check,
    decimal,
    digest,
)


def summarize(bodies, mode):
    check(
        mode in (
            "OfflineOnly",
            "SupervisedLive",
        ),

        "explicit mode required",
    )

    seen = {}

    clients = set()
    venue_orders = set()
    entries = set()

    groups = {}

    duplicates = 0

    for body in bodies:
        scope = body["scope"]

        check(
            scope["mode"] == mode,

            "mixed execution mode",
        )

        export_id = body["export_id"]

        fingerprint = digest(body)

        if export_id in seen:
            check(
                seen[export_id] == fingerprint,

                "conflicting export identity",
            )

            duplicates += 1

            continue

        seen[export_id] = fingerprint

        prefix = (
            body["venue"],
            scope["portfolio_id"],
        )

        client = prefix + (
            scope["client_order_id"],
        )

        order = prefix + (
            scope["venue_order_id"],
        )

        check(
            client not in clients
            and order not in venue_orders,

            "reused order identity",
        )

        clients.add(client)
        venue_orders.add(order)

        for row in body["executions"]:
            entry = prefix + (
                row["entry_id"],
            )

            check(
                entry not in entries,

                "reused venue entry identity",
            )

            entries.add(entry)

        key = prefix + (
            scope["product_id"],
        )

        group = groups.setdefault(
            key,
            [0, 0, 0, 0],
        )

        group[0] += 1

        group[1] += (
            body["totals"]["execution_count"]
        )

        group[2] += atoms(
            body["totals"]["filled_base"]
        )

        group[3] += atoms(
            body["totals"]["gross_quote"]
        )

    return {
        "mode": mode,

        "unique_exports": len(seen),
        "duplicate_exports": duplicates,

        "groups": [
            {
                "venue": key[0],
                "portfolio_id": key[1],
                "product_id": key[2],

                "order_count": values[0],
                "execution_count": values[1],

                "filled_base": decimal(values[2]),
                "gross_quote": decimal(values[3]),
            }

            for key, values in sorted(
                groups.items()
            )
        ],

        "accounting_posted": False,
        "trading_authorized": False,
    }
