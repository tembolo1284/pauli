import json
from pathlib import Path
import sys
import tempfile
import unittest


SCRIPTS = Path(__file__).resolve().parents[1]

sys.path.insert(0, str(SCRIPTS))

import planck_paper_interruption as interruption
import planck_paper_journal_audit as audit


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

stage, endpoint, state_name = sys.argv[1:]

state = Path(state_name)

assert endpoint == "127.0.0.1:12345"

first, second = map(int, sys.stdin.read().split())

assert first > 0
assert second > 0
assert first != second

assert not any(
    name.startswith("COINBASE_")
    for name in os.environ
)

if stage == "interrupt":
    state.mkdir()

    for role in ("maker", "taker"):
        directory = state / role
        directory.mkdir()

        for name in (
            "ids.journal",
            "reports.journal",
            "orders.journal",
            "claims.journal",
            "cancels.journal",
        ):
            (directory / name).write_text(
                f"{role}:{name}\\n"
            )

    (state / "interrupted.receipt").write_text("prefix\\n")

    print("interrupt")

elif stage == "recover":
    with (state / "maker/reports.journal").open("ab") as file:
        file.write(b"report-2\\nreport-3\\n")

    (state / "recovered.receipt").write_text("terminal\\n")

    print("recover")

elif stage == "verify":
    (state / "verified.receipt").write_bytes(
        (state / "recovered.receipt").read_bytes()
    )

    print("verify")

else:
    raise SystemExit(5)
"""


class InterruptionTests(unittest.TestCase):

    def run_fixture(
        self,
        directory: str,
        stage_source: str = STAGE_SOURCE,
    ):
        base = Path(directory)

        venue = write_executable(
            base / "venue",
            VENUE_SOURCE,
        )

        binary = write_executable(
            base / "client",
            stage_source,
        )

        run, passed = interruption.run_interruption_lab(
            venue,
            binary,
            base / "artifacts",
        )

        result = json.loads(
            (run / "result.json").read_text()
        )

        return run, passed, result

    def test_three_stages_preserve_claims_and_terminal_state(self):
        with tempfile.TemporaryDirectory() as directory:
            run, passed, result = self.run_fixture(
                directory
            )

            self.assertTrue(passed)
            self.assertEqual(result["interrupt_exit"], 0)
            self.assertEqual(result["recover_exit"], 0)
            self.assertEqual(result["verify_exit"], 0)

            for field in (
                "maker_report_append_only",
                "other_journals_unchanged",
                "verification_journals_unchanged",
                "receipt_match",
                "venue_clean_shutdown",
            ):
                self.assertTrue(
                    result[field],
                    field,
                )

            self.assertGreater(
                result["maker_report_bytes_added"],
                0,
            )

            summary = json.loads(
                (run / "journal-audit.json").read_text()
            )

            self.assertEqual(
                len(summary["interrupted"]),
                10,
            )

            self.assertEqual(
                summary["recovered"],
                summary["verified"],
            )

            changed = {
                path
                for path in audit.JOURNAL_PATHS
                if (
                    summary["interrupted"][path]
                    != summary["recovered"][path]
                )
            }

            self.assertEqual(
                changed,
                {audit.MAKER_REPORTS},
            )

            self.assertFalse(
                (run / "clients.txt").exists()
            )

    def test_failed_interruption_stops_later_stages(self):
        with tempfile.TemporaryDirectory() as directory:
            run, passed, result = self.run_fixture(
                directory,
                STAGE_SOURCE.replace(
                    '    print("interrupt")',
                    '    raise SystemExit(11)',
                ),
            )

            self.assertFalse(passed)

            self.assertEqual(
                result["interrupt_exit"],
                11,
            )

            self.assertIsNone(result["recover_exit"])
            self.assertIsNone(result["verify_exit"])

            self.assertFalse(
                (run / "recover.log").exists()
            )

    def test_failed_recovery_does_not_retry(self):
        with tempfile.TemporaryDirectory() as directory:
            run, passed, result = self.run_fixture(
                directory,
                STAGE_SOURCE.replace(
                    '    print("recover")',
                    '    raise SystemExit(12)',
                ),
            )

            self.assertFalse(passed)

            self.assertEqual(
                result["recover_exit"],
                12,
            )

            self.assertIsNone(result["verify_exit"])

            self.assertFalse(
                (run / "verify.log").exists()
            )

    def test_changed_claim_blocks_verification(self):
        with tempfile.TemporaryDirectory() as directory:
            _, passed, result = self.run_fixture(
                directory,
                STAGE_SOURCE.replace(
                    '    print("recover")',
                    (
                        '    (state / "maker/claims.journal")'
                        '.write_bytes(b"changed")'
                    ),
                ),
            )

            self.assertFalse(passed)

            self.assertEqual(
                result["recover_exit"],
                0,
            )

            self.assertIsNone(result["verify_exit"])

            self.assertFalse(
                result["other_journals_unchanged"]
            )

    def test_rewritten_report_history_is_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            _, passed, result = self.run_fixture(
                directory,
                STAGE_SOURCE.replace(
                    '    print("recover")',
                    (
                        '    (state / "maker/reports.journal")'
                        '.write_bytes(b"replacement")'
                    ),
                ),
            )

            self.assertFalse(passed)

            self.assertFalse(
                result["maker_report_append_only"]
            )

            self.assertIsNone(result["verify_exit"])

    def test_verification_must_not_mutate_any_journal(self):
        with tempfile.TemporaryDirectory() as directory:
            _, passed, result = self.run_fixture(
                directory,
                STAGE_SOURCE.replace(
                    '    print("verify")',
                    (
                        '    (state / "taker/claims.journal")'
                        '.write_bytes(b"changed")'
                    ),
                ),
            )

            self.assertFalse(passed)

            self.assertEqual(
                result["verify_exit"],
                0,
            )

            self.assertFalse(
                result["verification_journals_unchanged"]
            )

    def test_different_final_receipts_fail(self):
        with tempfile.TemporaryDirectory() as directory:
            _, passed, result = self.run_fixture(
                directory,
                STAGE_SOURCE.replace(
                    '    print("verify")',
                    (
                        '    (state / "verified.receipt")'
                        '.write_text("changed")'
                    ),
                ),
            )

            self.assertFalse(passed)

            self.assertTrue(
                result["verification_journals_unchanged"]
            )

            self.assertFalse(result["receipt_match"])

    def test_audit_rejects_missing_and_symlink_journals(self):
        with tempfile.TemporaryDirectory() as directory:
            state = Path(directory)

            for role in ("maker", "taker"):
                (state / role).mkdir()

            for relative in audit.JOURNAL_PATHS:
                (state / relative).write_bytes(b"header")

            self.assertEqual(
                len(audit.snapshot(state)),
                10,
            )

            target = state / audit.MAKER_REPORTS

            target.unlink()

            with self.assertRaises(ValueError):
                audit.snapshot(state)

            target.symlink_to(
                state / "maker/ids.journal"
            )

            with self.assertRaises(ValueError):
                audit.snapshot(state)

    def test_audit_rejects_recovery_without_report_append(self):
        original = {
            path: b"header"
            for path in audit.JOURNAL_PATHS
        }

        with self.assertRaises(ValueError):
            audit.require_recovery_append(
                original,
                dict(original),
            )

        changed = dict(original)

        changed[audit.MAKER_REPORTS] += b"new-report"

        self.assertEqual(
            audit.require_recovery_append(
                original,
                changed,
            ),
            len(b"new-report"),
        )

        audit.require_unchanged(
            changed,
            dict(changed),
        )

        with self.assertRaises(ValueError):
            audit.require_unchanged(
                original,
                changed,
            )


if __name__ == "__main__":
    unittest.main()
