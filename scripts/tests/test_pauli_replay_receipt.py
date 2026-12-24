import json
import sys
import tempfile
import unittest

from pathlib import Path


sys.path.insert(
    0,
    str(
        Path(__file__).resolve().parents[1]
    ),
)

from pauli_replay_fixtures import (
    FIXTURE,
    distinct,
    original,
    write_export,
)

from pauli_replay_model import ReplayScope

from pauli_replay_receipt import (
    MAX_EXPORTS,
    receipt_bytes,
    verify_receipt,
)


class ReplayReceiptTests(unittest.TestCase):

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()

        self.addCleanup(self.temp.cleanup)

        self.root = Path(self.temp.name)

        self.scope = ReplayScope(
            "OfflineOnly",
            "paper-portfolio-001",
            "BTC-USD",
        )

    def make(self, name, body):
        return write_export(
            self.root / name,
            body,
        )

    def receipt(self, *paths):
        return receipt_bytes(
            self.scope,
            paths,
        )

    def test_golden_receipt(self):
        expected = FIXTURE.with_name(
            "execution-replay-v1.json"
        )

        self.assertEqual(
            self.receipt(FIXTURE),
            expected.read_bytes(),
        )

    def test_exact_atoms_and_unverified_fees(self):
        body = json.loads(
            self.receipt(FIXTURE)
        )["body"]

        order = body["orders"][0]

        self.assertEqual(
            order["filled_base_atoms"],
            "10000000000000000",
        )

        self.assertEqual(
            order["unfilled_base_atoms"],
            "10000000000000000",
        )

        self.assertEqual(
            order["gross_quote_atoms"],
            "999850000000000000",
        )

        self.assertEqual(
            order["commission_reported_atoms"],
            "3000000000000000",
        )

        self.assertIsNone(
            order["executions"][0]["commission_currency"]
        )

        for key in (
            "source_provenance_verified",
            "account_mapping_verified",
            "fee_denomination_verified",
            "wallet_reconciled",
            "accounting_posted",
            "reservation_released",
            "trading_authorized",
        ):
            self.assertIs(
                body[key],
                False,
            )

    def test_duplicates_and_order_are_deterministic(self):
        other = self.make(
            "other.json",
            distinct(original(), "-2"),
        )

        data = self.receipt(
            FIXTURE,
            other,
        )

        self.assertEqual(
            data,
            self.receipt(
                other,
                FIXTURE,
                FIXTURE,
            ),
        )

        self.assertEqual(
            self.receipt(FIXTURE),
            self.receipt(FIXTURE, FIXTURE),
        )

        totals = json.loads(data)["body"]["totals"]

        self.assertEqual(
            totals,
            {
                "order_count": 2,
                "execution_count": 4,
                "filled_base_atoms": "20000000000000000",
                "gross_quote_atoms": "1999700000000000000",
            },
        )

    def test_conflicting_export(self):
        body = original()

        body["completion_sha256"] = "e" * 64

        with self.assertRaisesRegex(
            ValueError,
            "conflicting export",
        ):
            self.receipt(
                FIXTURE,
                self.make("conflict.json", body),
            )

    def test_reused_entry(self):
        body = distinct(
            original(),
            "-2",
            reuse_entry=True,
        )

        with self.assertRaisesRegex(
            ValueError,
            "reused venue entry",
        ):
            self.receipt(
                FIXTURE,
                self.make("entry.json", body),
            )

    def test_reused_trade(self):
        body = distinct(
            original(),
            "-2",
            reuse_trade=True,
        )

        with self.assertRaisesRegex(
            ValueError,
            "reused trade",
        ):
            self.receipt(
                FIXTURE,
                self.make("trade.json", body),
            )

    def test_wrong_mode_and_portfolio(self):
        for mode, portfolio in (
            (
                "SupervisedLive",
                "paper-portfolio-001",
            ),
            (
                "OfflineOnly",
                "different-portfolio",
            ),
        ):
            scope = ReplayScope(
                mode,
                portfolio,
                "BTC-USD",
            )

            with self.assertRaises(ValueError):
                receipt_bytes(
                    scope,
                    [FIXTURE],
                )

    def test_wrong_product(self):
        with self.assertRaises(ValueError):
            ReplayScope(
                "OfflineOnly",
                "paper-portfolio-001",
                "ETH-USD",
            )

    def test_zero_fill_terminal_retained(self):
        body = original()

        body["executions"] = []

        body["totals"] = {
            "execution_count": 0,
            "filled_base": "0",
            "gross_quote": "0",
            "commission_reported": "0",
        }

        order = json.loads(
            self.receipt(
                self.make("zero.json", body)
            )
        )["body"]["orders"][0]

        self.assertEqual(
            order["executions"],
            [],
        )

        self.assertEqual(
            order["unfilled_base_atoms"],
            "20000000000000000",
        )

        self.assertEqual(
            order["terminal_status"],
            "CANCELLED",
        )

    def test_verify_requires_original_evidence(self):
        data = self.receipt(FIXTURE)

        verify_receipt(
            data,
            self.scope,
            [FIXTURE, FIXTURE],
        )

        with self.assertRaises(ValueError):
            verify_receipt(
                data + b" ",
                self.scope,
                [FIXTURE],
            )

        other = self.make(
            "different.json",
            distinct(original(), "-2"),
        )

        with self.assertRaises(ValueError):
            verify_receipt(
                data,
                self.scope,
                [FIXTURE, other],
            )

    def test_empty_oversized_and_missing_input(self):
        with self.assertRaises(ValueError):
            self.receipt()

        with self.assertRaises(ValueError):
            self.receipt(
                *([FIXTURE] * (MAX_EXPORTS + 1))
            )

        with self.assertRaises(OSError):
            self.receipt(
                self.root / "missing.json"
            )
