import copy
import sys
import unittest
from pathlib import Path


ROOT = Path(
    __file__
).resolve().parents[2]

sys.path.insert(
    0,
    str(ROOT / "scripts"),
)

from pauli_execution_export import (
    digest,
    load,
    validate,
)

from pauli_execution_export_index import summarize


FIXTURE = (
    ROOT
    / "crates/pauli-submit/fixtures/execution-export-v1.json"
)


def distinct(
    original,
    portfolio=None,
    reuse_entries=False,
):
    body = copy.deepcopy(
        original
    )

    scope = body["scope"]

    if portfolio is not None:
        scope["portfolio_id"] = portfolio

    scope["client_order_id"] += "-2"

    scope["venue_order_id"] += "-2"

    body["export_id"] = digest([
        "pauli-execution-export-v1",

        scope["mode"],
        body["venue"],

        scope["portfolio_id"],
        scope["client_order_id"],
        scope["venue_order_id"],
    ])

    for row in body["executions"]:
        if not reuse_entries:
            row["entry_id"] += "-2"

        row["execution_id"] = digest([
            "pauli-execution-entry-v1",

            scope["mode"],
            body["venue"],

            scope["portfolio_id"],
            scope["venue_order_id"],

            row["entry_id"],
        ])

    return validate(
        {
            "schema": "pauli.execution-export.v1",

            "body_sha256": digest(body),

            "body": body,
        },
        "OfflineOnly",
    )


class IndexTests(unittest.TestCase):

    def setUp(self):
        self.body = load(
            FIXTURE,
            "OfflineOnly",
        )

    def test_duplicate_export_does_not_double_count(self):
        report = summarize(
            [
                self.body,
                self.body,
            ],
            "OfflineOnly",
        )

        self.assertEqual(
            report["unique_exports"],
            1,
        )

        self.assertEqual(
            report["duplicate_exports"],
            1,
        )

        self.assertEqual(
            report["groups"][0]["filled_base"],
            "0.01",
        )

    def test_distinct_orders_aggregate_exactly(self):
        report = summarize(
            [
                self.body,
                distinct(self.body),
            ],
            "OfflineOnly",
        )

        self.assertEqual(
            report["unique_exports"],
            2,
        )

        self.assertEqual(
            report["groups"][0]["execution_count"],
            4,
        )

        self.assertEqual(
            report["groups"][0]["gross_quote"],
            "1.9997",
        )

    def test_portfolios_do_not_mix(self):
        report = summarize(
            [
                self.body,
                distinct(
                    self.body,
                    portfolio="other-paper-portfolio",
                ),
            ],
            "OfflineOnly",
        )

        self.assertEqual(
            len(report["groups"]),
            2,
        )

    def test_conflicting_export_identity_fails(self):
        other = copy.deepcopy(
            self.body
        )

        other["completion_sha256"] = "e" * 64

        with self.assertRaises(ValueError):
            summarize(
                [
                    self.body,
                    other,
                ],
                "OfflineOnly",
            )

    def test_reused_entry_across_orders_fails(self):
        with self.assertRaises(ValueError):
            summarize(
                [
                    self.body,
                    distinct(
                        self.body,
                        reuse_entries=True,
                    ),
                ],
                "OfflineOnly",
            )

    def test_mixed_mode_refused(self):
        with self.assertRaises(ValueError):
            summarize(
                [
                    self.body,
                ],
                "SupervisedLive",
            )


if __name__ == "__main__":
    unittest.main()
