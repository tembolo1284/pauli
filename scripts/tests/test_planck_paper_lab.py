import importlib.util
import json
from pathlib import Path
import stat
import sys
import tempfile
import unittest


MODULE = (
    Path(__file__).resolve().parents[1]
    / "planck_paper_lab.py"
)

SPEC = importlib.util.spec_from_file_location(
    "planck_paper_lab",
    MODULE,
)

assert SPEC is not None and SPEC.loader is not None

lab = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(lab)


def executable(
    path: Path,
    source: str,
) -> Path:
    path.write_text(
        f"#!{sys.executable}\n{source}",
        encoding="utf-8",
    )
    path.chmod(0o700)
    return path


class PaperLabTests(unittest.TestCase):

    def test_only_concrete_loopback_ready_endpoint(self):
        self.assertIsNone(
            lab.ready_endpoint(
                "order entry on 127.0.0.1:1234\n"
            )
        )

        self.assertEqual(
            lab.ready_endpoint(
                "order entry on 127.0.0.1:1234\nready\n"
            ),
            "127.0.0.1:1234",
        )

        for bad in (
            "ready\n",
            "order entry on 0.0.0.0:1234\nready\n",
            "order entry on 127.0.0.1:0\nready\n",
            "order entry on 127.0.0.1:65536\nready\n",
            (
                "order entry on 127.0.0.1:1\n"
                "order entry on 127.0.0.1:2\n"
                "ready\n"
            ),
        ):
            with self.subTest(bad=bad), self.assertRaises(
                ValueError
            ):
                lab.ready_endpoint(bad)

    def test_command_is_local_restricted_and_durable(self):
        run = Path("/fictional/run")

        cmd = lab.venue_command(
            Path("/fictional/planckd"),
            run,
            4567,
        )

        for flag, value in (
            ("--listen", "127.0.0.1:0"),
            ("--feed", "127.0.0.1:4567"),
            ("--retransmit", "127.0.0.1:0"),
            ("--clients", str(run / "clients.txt")),
            ("--journal", str(run / "venue-journal")),
            ("--on-journal-failure", "stop"),
        ):
            self.assertEqual(
                cmd[cmd.index(flag) + 1],
                value,
            )

        self.assertIn("--durable", cmd)
        self.assertNotIn("--replicate", cmd)
        self.assertNotIn("--recovery", cmd)

    def test_fixture_tokens_are_distinct_and_nonzero(self):
        first, second = lab.fixture_tokens()

        self.assertNotEqual(first, second)

        self.assertTrue(
            0 < first < 2**64
            and 0 < second < 2**64
        )

    def test_runner_success_and_failure_preserve_separate_runs(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)

            venue = executable(
                base / "fake-venue",
                """
import signal
import time

signal.signal(signal.SIGTERM, lambda *_: exit(0))

print("order entry on 127.0.0.1:12345", flush=True)
print("ready", flush=True)

while True:
    time.sleep(0.1)
""",
            )

            good = executable(
                base / "good-probe",
                """
import os
import sys
from pathlib import Path

assert sys.argv[1:] == ["127.0.0.1:12345"]

first, second = map(int, sys.stdin.read().split())

assert first != second
assert first > 0
assert second > 0

assert Path("clients.txt").read_text() == f"7 {first}\\n8 {second}\\n"

assert not any(
    name.startswith("COINBASE_")
    for name in os.environ
)

print("mock probe passed")
""",
            )

            bad = executable(
                base / "bad-probe",
                "raise SystemExit(3)\n",
            )

            root = base / "artifacts"

            first, passed = lab.run_lab(
                venue,
                good,
                root,
            )

            self.assertTrue(passed)

            second, passed = lab.run_lab(
                venue,
                bad,
                root,
            )

            self.assertFalse(passed)
            self.assertNotEqual(first, second)

            for run, expected in (
                (first, "passed"),
                (second, "failed"),
            ):
                with self.subTest(run=run):
                    result = json.loads(
                        (run / "result.json").read_text()
                    )

                    self.assertEqual(
                        result["status"],
                        expected,
                    )

                    self.assertTrue(
                        result["venue_clean_shutdown"]
                    )

                    self.assertFalse(
                        (run / "clients.txt").exists()
                    )

                    self.assertTrue(
                        (run / "venue.log").is_file()
                    )

                    self.assertTrue(
                        (run / "probe.log").is_file()
                    )

                    self.assertTrue(
                        (run / "venue-journal").is_dir()
                    )

                    self.assertEqual(
                        stat.S_IMODE(run.stat().st_mode),
                        0o700,
                    )

    def test_early_venue_exit_fails_closed(self):
        with tempfile.TemporaryDirectory() as directory:
            base = Path(directory)

            venue = executable(
                base / "fake-venue",
                "raise SystemExit(9)\n",
            )

            probe = executable(
                base / "probe",
                "raise SystemExit(0)\n",
            )

            run, passed = lab.run_lab(
                venue,
                probe,
                base / "artifacts",
            )

            self.assertFalse(passed)

            result = json.loads(
                (run / "result.json").read_text()
            )

            self.assertEqual(
                result["venue_exit"],
                9,
            )

            self.assertIsNone(
                result["probe_exit"]
            )

            self.assertFalse(
                (run / "clients.txt").exists()
            )


if __name__ == "__main__":
    unittest.main()
