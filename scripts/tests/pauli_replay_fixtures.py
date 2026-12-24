"""Fictional export variations for offline replay tests only."""

import copy
import json

from pathlib import Path

from pauli_execution_export import digest


ROOT = Path(
    __file__
).resolve().parents[2]

FIXTURE = (
    ROOT
    / "crates/pauli-submit/fixtures/execution-export-v1.json"
)


def original():
    return json.loads(
        FIXTURE.read_text()
    )["body"]


def distinct(
    body,
    suffix,
    *,
    reuse_entry=False,
    reuse_trade=False,
):
    result = copy.deepcopy(body)

    scope = result["scope"]

    scope["client_order_id"] += suffix

    scope["venue_order_id"] += suffix

    result["export_id"] = digest([
        "pauli-execution-export-v1",
        scope["mode"],
        result["venue"],
        scope["portfolio_id"],
        scope["client_order_id"],
        scope["venue_order_id"],
    ])

    for row in result["executions"]:

        if not reuse_entry:
            row["entry_id"] += suffix

        if not reuse_trade:
            row["trade_id"] += suffix

        row["execution_id"] = digest([
            "pauli-execution-entry-v1",
            scope["mode"],
            result["venue"],
            scope["portfolio_id"],
            scope["venue_order_id"],
            row["entry_id"],
        ])

    return result


def write_export(path, body):
    path.write_text(
        json.dumps({
            "schema": "pauli.execution-export.v1",
            "body_sha256": digest(body),
            "body": body,
        }),
        encoding="utf-8",
    )

    return path
