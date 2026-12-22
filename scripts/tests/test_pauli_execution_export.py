import copy
import json
import sys
import tempfile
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


FIXTURE = (
    ROOT
    / "crates/pauli-submit/fixtures/execution-export-v1.json"
)


class ExportTests(unittest.TestCase):

    def setUp(self):
        self.envelope = json.loads(
            FIXTURE.read_text()
        )

    def rehash(self):
        self.envelope["body_sha256"] = digest(
            self.envelope["body"]
        )

        return self.envelope

    def test_fictional_fixture(self):
        body = load(
            FIXTURE,
            "OfflineOnly",
        )

        self.assertEqual(
            body["totals"]["gross_quote"],
            "0.99985",
        )

        self.assertEqual(
            len(body["executions"]),
            2,
        )

    def test_mode_isolation(self):
        with self.assertRaises(ValueError):
            validate(
                self.envelope,
                "SupervisedLive",
            )

    def test_hash_mismatch(self):
        self.envelope["body"]["limit_price"] = "100"

        with self.assertRaises(ValueError):
            validate(
                self.envelope,
                "OfflineOnly",
            )

    def test_rehashed_economic_disagreement_fails(self):
        self.envelope["body"]["executions"][0][
            "gross_quote"
        ] = "0.5"

        with self.assertRaises(ValueError):
            validate(
                self.rehash(),
                "OfflineOnly",
            )

    def test_rehashed_identity_mismatch_fails(self):
        self.envelope["body"]["executions"][0][
            "execution_id"
        ] = "a" * 64

        with self.assertRaises(ValueError):
            validate(
                self.rehash(),
                "OfflineOnly",
            )

    def test_rehashed_duplicate_entry_fails(self):
        rows = self.envelope["body"]["executions"]

        rows.append(
            copy.deepcopy(rows[0])
        )

        with self.assertRaises(ValueError):
            validate(
                self.rehash(),
                "OfflineOnly",
            )

    def test_unsupported_fee_currency_is_not_assumed(self):
        self.envelope["body"]["executions"][0][
            "commission_currency"
        ] = "USD"

        with self.assertRaises(ValueError):
            validate(
                self.rehash(),
                "OfflineOnly",
            )

    def test_unearned_accounting_authority_fails(self):
        self.envelope["body"][
            "accounting_posted"
        ] = True

        with self.assertRaises(ValueError):
            validate(
                self.rehash(),
                "OfflineOnly",
            )

    def test_duplicate_json_keys_refused(self):
        with tempfile.TemporaryDirectory() as directory:
            path = (
                Path(directory) / "export.json"
            )

            path.write_text(
                '{"schema":"a","schema":"b"}'
            )

            with self.assertRaises(ValueError):
                load(
                    path,
                    "OfflineOnly",
                )

    def test_zero_fill_cancelled_is_valid(self):
        body = self.envelope["body"]

        body["executions"] = []

        body["totals"] = {
            "execution_count": 0,
            "filled_base": "0",
            "gross_quote": "0",
            "commission_reported": "0",
        }

        validate(
            self.rehash(),
            "OfflineOnly",
        )


if __name__ == "__main__":
    unittest.main()
