import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import coinbase_pilot_timing as runner


def sample():
    base = dict(
        version=1, client_order_id="demo", product_id="BTC-USD",
        budget_cents=2500, review_digest="a" * 64, live_authorization=False,
        order_claim_created=False, submission_requests=0, cancellation_requests=0,
    )
    timing = dict(
        base, mode="view-only-validation-timing", initial_window_ms=20000,
        setup_ms=100, venue_rounds_ms=[500, 600, 700], final_admission_ms=0,
        total_ms=1900, remaining_ms=18100,
    )
    return dict(
        base, mode="view-only-practice", timing=timing, initial_window_ms=30000,
        review_ms=10000, input_ms=9900, total_ms=11901, remaining_ms=18099,
    )


class PracticeReports(unittest.TestCase):
    def test_invalid_runs(self):
        for field, bad in [
            ("input_ms", True), ("input_ms", 10001), ("review_ms", 10002),
            ("remaining_ms", 18100), ("mode", "offline-practice"),
            ("live_authorization", True), ("order_claim_created", 0),
            ("timing.review_digest", "b" * 64), ("timing.submission_requests", 1),
            ("timing.client_order_id", "other"), ("timing.initial_window_ms", 31000),
            ("timing.remaining_ms", 18098),
        ]:
            with self.subTest(field=field):
                data = sample()
                target = data["timing"] if "." in field else data
                target[field.split(".")[-1]] = bad
                with self.assertRaises(ValueError):
                    runner.validate_practice(data, "demo")

    def test_no_terminal_stops_before_preview(self):
        with patch.object(sys.stdin, "isatty", return_value=False), \
             patch.object(runner.subprocess, "run") as cargo:
            with self.assertRaises(ValueError):
                runner.run(Path("."), practice=True)
            cargo.assert_not_called()

    def test_only_preview_and_practice(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            for name in ("claims", "locks"):
                (root / "artifacts/coinbase-live" / name).mkdir(parents=True)
            calls = []

            def fake(args, **kwargs):
                calls.append(args[args.index("--example") + 1])
                if args[1] == "run" and calls[-1] == "market_preview":
                    record = {"order_payload": {"client_order_id": "demo"}}
                    Path(args[-1]).write_text(json.dumps({"record": record}))
                if args[1] == "run" and calls[-1] == "pilot_practice":
                    self.assertEqual(args[-2], "--practice-only")
                return subprocess.CompletedProcess(args, 0, json.dumps(sample()))

            with patch.object(sys.stdin, "isatty", return_value=True), \
                 patch.object(sys.stderr, "isatty", return_value=True), \
                 patch.object(runner.paths, "credentials", return_value=root / "absent"), \
                 patch.object(runner.paths, "require_ignored"), \
                 patch.object(runner.subprocess, "run", side_effect=fake), patch("builtins.print"):
                runner.run(root, practice=True)
            self.assertEqual(calls, ["market_preview", "pilot_practice"] * 2)
            saved, = root.rglob("practice.json")
            self.assertEqual(json.loads(saved.read_text()), sample())
