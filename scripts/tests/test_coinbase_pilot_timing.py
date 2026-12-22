import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from unittest.mock import patch


sys.path.insert(
    0,
    str(Path(__file__).resolve().parents[1]),
)

import coinbase_pilot_timing as timing


def sample():
    return dict(
        version=1,
        mode="view-only-validation-timing",
        product_id="BTC-USD",
        client_order_id="fixture",
        budget_cents=2500,
        live_authorization=False,
        order_claim_created=False,
        submission_requests=0,
        cancellation_requests=0,
        setup_ms=10,
        venue_rounds_ms=[20, 30, 40],
        final_admission_ms=1,
        total_ms=101,
        initial_window_ms=30000,
        remaining_ms=29899,
    )


class TimingTests(unittest.TestCase):
    def test_report(self):
        timing.validate(
            sample(),
            "fixture",
        )

        for key, bad in [
            ("venue_rounds_ms", [20, 70]),
            ("remaining_ms", 29900),
            ("total_ms", 99),
            ("order_claim_created", 0),
            ("live_authorization", True),
            ("submission_requests", False),
            ("cancellation_requests", 1),
            ("client_order_id", "other"),
        ]:
            with (
                self.subTest(key=key),
                self.assertRaises(ValueError),
            ):
                timing.validate(
                    {
                        **sample(),
                        key: bad,
                    },
                    "fixture",
                )

    def exercise(self, fail):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp).resolve()

            for name in ("claims", "locks"):
                (
                    root / "artifacts/coinbase-live" / name
                ).mkdir(parents=True)

            commands = []

            def fake(args, **kwargs):
                commands.append(args)

                if (
                    args[1] == "run"
                    and "market_preview" in args
                ):
                    if fail:
                        raise subprocess.CalledProcessError(
                            1,
                            args,
                        )

                    data = {
                        "record": {
                            "order_payload": {
                                "client_order_id": "fixture"
                            }
                        }
                    }

                    Path(args[-1]).write_text(
                        json.dumps(data)
                    )

                return subprocess.CompletedProcess(
                    args,
                    0,
                    json.dumps(sample()),
                )

            with (
                patch.object(
                    timing.paths,
                    "credentials",
                    return_value=root / "absent",
                ),
                patch.object(
                    timing.paths,
                    "require_ignored",
                ),
                patch.object(
                    timing.subprocess,
                    "run",
                    side_effect=fake,
                ),
                patch("builtins.print"),
            ):
                if fail:
                    with self.assertRaises(
                        subprocess.CalledProcessError
                    ):
                        timing.run(root)
                else:
                    timing.run(root)

            examples = [
                c[c.index("--example") + 1]
                for c in commands
                if c[1] == "run"
            ]

            self.assertEqual(
                examples,
                ["market_preview"]
                + (
                    []
                    if fail
                    else ["pilot_timing"]
                ),
            )

            self.assertEqual(
                len(list(root.rglob("timing.json"))),
                int(not fail),
            )

    def test_only_preview_and_probe(self):
        self.exercise(False)

    def test_failure_stops_before_probe(self):
        self.exercise(True)
