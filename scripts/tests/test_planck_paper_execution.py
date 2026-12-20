import json
from pathlib import Path
import sys
import tempfile
import unittest


SCRIPTS = Path(__file__).resolve().parents[1]

sys.path.insert(0, str(SCRIPTS))

import planck_paper_execution as execution


def write_executable(
    path: Path,
    source: str,
) -> Path:
    path.write_text(
        f"#!{sys.executable}\n{source}",
        encoding="utf-8",
    )

    path.chmod(0o700)

    return path


VENUE_SOURCE = """
import signal
import time

signal.signal(signal.SIGTERM, lambda *_: exit(0))

print("order entry on 127.0.0.1:12345", flush=True)
print("ready", flush=True)

while True:
    time.sleep(0.1)
"""


STAGE_SOURCE = """
import os
from pathlib import Path
import sys

mode, endpoint, state_name = sys.argv[1:]

assert endpoint == "127.0.0.1:12345"

state = Path(state_name)

first, second = map(int, sys.stdin.read().split())

assert first > 0
assert second > 0
assert first != second

assert not any(
    key.startswith("COINBASE_")
    for key in os.environ
)

if mode == "execute":
    state.mkdir()

    (state / "executed.receipt").write_text(
        "fictional-match=1\\n"
    )

    print("execute")

elif mode == "recover":
    assert state.exists()

    (state / "recovered.receipt").write_bytes(
        (state / "executed.receipt").read_bytes()
    )

    print("recover")

else:
    raise SystemExit(5)
"""


class PaperExecutionTests(unittest.TestCase):

    def run_fixture(
        self,
        directory: str,
        stage_source: str = STAGE_SOURCE,
    ):
        base = Path(directory)

        venue = write_executable(
            base / "fake-venue",
            VENUE_SOURCE,
        )

        binary = write_executable(
            base / "fake-execution",
            stage_source,
        )

        run, passed = execution.run_execution_lab(
            venue,
            binary,
            base / "artifacts",
        )

        result = json.loads(
            (run / "result.json").read_text()
        )

        return run, passed, result

    def test_two_separate_stages_and_identical_receipts(self):
        with tempfile.TemporaryDirectory() as directory:
            run, passed, result = self.run_fixture(
                directory
            )

            self.assertTrue(passed)
            self.assertEqual(result["status"], "passed")
            self.assertEqual(result["execute_exit"], 0)
            self.assertEqual(result["recover_exit"], 0)
            self.assertTrue(result["receipt_match"])
            self.assertTrue(result["venue_clean_shutdown"])

            self.assertEqual(
                (run / "execute.log").read_text().strip(),
                "execute",
            )

            self.assertEqual(
                (run / "recover.log").read_text().strip(),
                "recover",
            )

            self.assertFalse(
                (run / "clients.txt").exists()
            )

    def test_failed_execution_does_not_retry_or_recover(self):
        with tempfile.TemporaryDirectory() as directory:
            run, passed, result = self.run_fixture(
                directory,
                """
from pathlib import Path
import sys

assert sys.argv[1] == "execute"

Path(sys.argv[3]).mkdir()

raise SystemExit(11)
""",
            )

            self.assertFalse(passed)

            self.assertEqual(
                result["execute_exit"],
                11,
            )

            self.assertIsNone(result["recover_exit"])

            self.assertFalse(
                (run / "recover.log").exists()
            )

            self.assertTrue(
                (run / "pauli-state").is_dir()
            )

            self.assertTrue(
                result["venue_clean_shutdown"]
            )

    def test_failed_recovery_is_not_retried(self):
        with tempfile.TemporaryDirectory() as directory:
            run, passed, result = self.run_fixture(
                directory,
                STAGE_SOURCE.replace(
                    '    print("recover")',
                    '    raise SystemExit(12)',
                ),
            )

            self.assertFalse(passed)
            self.assertEqual(result["execute_exit"], 0)
            self.assertEqual(result["recover_exit"], 12)
            self.assertFalse(result["receipt_match"])

            self.assertTrue(
                (run / "recover.log").exists()
            )

    def test_successful_processes_with_different_economics_fail(self):
        with tempfile.TemporaryDirectory() as directory:
            _, passed, result = self.run_fixture(
                directory,
                STAGE_SOURCE.replace(
                    '    print("recover")',
                    (
                        '    (state / "recovered.receipt")'
                        '.write_text("changed")'
                    ),
                ),
            )

            self.assertFalse(passed)
            self.assertEqual(result["execute_exit"], 0)
            self.assertEqual(result["recover_exit"], 0)
            self.assertFalse(result["receipt_match"])

            self.assertTrue(
                result["venue_clean_shutdown"]
            )

    def test_missing_and_empty_receipts_are_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)

            self.assertFalse(
                execution.receipts_match(root)
            )

            (root / "executed.receipt").write_bytes(b"")
            (root / "recovered.receipt").write_bytes(b"")

            self.assertFalse(
                execution.receipts_match(root)
            )

    def test_repeated_runs_preserve_independent_artifacts(self):
        with tempfile.TemporaryDirectory() as directory:
            first, first_passed, _ = self.run_fixture(
                directory
            )

            second, second_passed, _ = self.run_fixture(
                directory
            )

            self.assertTrue(first_passed)
            self.assertTrue(second_passed)
            self.assertNotEqual(first, second)

            for run in (first, second):
                self.assertTrue(
                    (run / "result.json").is_file()
                )

                self.assertTrue(
                    (
                        run
                        / "pauli-state"
                        / "executed.receipt"
                    ).is_file()
                )

                self.assertTrue(
                    (
                        run
                        / "pauli-state"
                        / "recovered.receipt"
                    ).is_file()
                )


if __name__ == "__main__":
    unittest.main()
