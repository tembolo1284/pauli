"""Offline integration tests using fresh disposable state."""

import copy
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import coinbase_pilot_drill as drill


class DrillTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(tmp.cleanup)
        cls.states = Path(tmp.name) / "states"
        cls.summary = json.loads(drill.cargo("pilot_drill", "--offline", cls.states))
        cls.rows = drill.validate(cls.summary)
        state = cls.states / "complete"
        attempt, = (state / "claims").glob("*.attempt.json")
        cls.args = ("pilot_posttrade", "verify", attempt, state / "locks")
        cls.first = drill.cargo(*cls.args)

    def test_replay(self):
        drill.replay(self.rows[-1], self.first, drill.cargo(*self.args))

    def test_different_bytes(self):
        with self.assertRaises(ValueError):
            drill.replay(self.rows[-1], self.first, self.first + b"\n")

    def test_altered_reports(self):
        for field, value in [
            ("approved_budget_cents", None), ("trading_authorized", True),
            ("plan_digest", "bad"), ("submission_requests", False),
            ("attempt_state", "ClaimOnly"),
            ("details.cash.status", "NoApprovedCap"),
            ("details.cash.recovered_value_plus_commission", "12.37495"),
            ("details.audit.unique_fills", 1),
            ("details.completion_verified", False),
        ]:
            with self.subTest(field=field):
                report = json.loads(self.first)
                target = report
                *keys, last = field.split(".")
                for key in keys:
                    target = target[key]
                target[last] = value
                raw = json.dumps(report).encode()
                with self.assertRaises(ValueError):
                    drill.replay(self.rows[-1], raw, raw)

    def test_invalid_summary(self):
        for change in [
            {"case": "../complete"}, {"completed": True},
            {"simulated_submissions": 1}, {"simulated_cancellations": 1},
        ]:
            summary = copy.deepcopy(self.summary)
            summary["cases"][1].update(change)
            with self.assertRaises(ValueError):
                drill.validate(summary)

    def test_no_live_option(self):
        with patch.object(sys, "argv", ["drill", "--live"]):
            with self.assertRaises(SystemExit):
                drill.main()

    def test_existing_state_refused(self):
        with self.assertRaises(subprocess.CalledProcessError) as error:
            drill.cargo("pilot_drill", "--offline", self.states, stderr=subprocess.PIPE)
        self.assertIn(b"AlreadyExists", error.exception.stderr)

    def test_corrupt_checkpoint(self):
        state = self.states / "checkpoint"
        attempt, = (state / "claims").glob("*.attempt.json")
        args = ("pilot_posttrade", "verify", attempt, state / "locks")
        drill.cargo(*args)
        journal, = attempt.with_suffix(".terminal").rglob("journal.bin")
        journal.write_bytes(b"truncated")
        with self.assertRaises(subprocess.CalledProcessError) as error:
            drill.cargo(*args, stderr=subprocess.PIPE)
        self.assertIn(b"journal checksum mismatch", error.exception.stderr)


if __name__ == "__main__":
    unittest.main()
