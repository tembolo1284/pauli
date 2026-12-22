"""Offline CLI tests; Cargo is replaced by a harmless fixture."""

import contextlib
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch


sys.path.insert(
    0,
    str(Path(__file__).resolve().parents[1]),
)

import coinbase_pilot_posttrade as runner
import pilot_posttrade_paths as paths
import pilot_posttrade_manifest as manifests


class PosttradeTests(unittest.TestCase):

    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()

        self.addCleanup(
            self.scratch.cleanup
        )

        self.root = Path(
            self.scratch.name
        ).resolve()

        self.previous = Path.cwd()

        os.chdir(self.root)

        self.addCleanup(
            os.chdir,
            self.previous,
        )

        subprocess.run(
            ["git", "init", "-q"],
            check=True,
        )

        (self.root / ".gitignore").write_text(
            "/artifacts/\n.env_dev\n"
        )

        (
            self.root / "crates/pauli-submit"
        ).mkdir(
            parents=True
        )

        (
            self.root / "crates/pauli-submit/Cargo.toml"
        ).touch()

        self.claims = (
            self.root
            / "artifacts/coinbase-live/claims"
        )

        self.claims.mkdir(
            parents=True
        )

        (
            self.claims.parent / "locks"
        ).mkdir()

        self.attempt = self.claims / (
            "a" * 64 + ".attempt.json"
        )

        self.attempt.write_text("{}")

        self.env = (
            self.root / ".env_dev"
        )

        self.env.write_text(
            "# fictional credentials only\n"
        )

        self.env.chmod(0o600)

    def invoke(self, action, *extra, code=0):
        calls = []

        actual_run = subprocess.run

        def fake(command, **kw):
            if command[0] == "git":
                return actual_run(
                    command,
                    **kw,
                )

            calls.append(command)

            if action == "capture" and code == 0:
                Path(
                    command[-1]
                ).write_text("{}")

            kw["stdout"].write(
                json.dumps({
                    "version": 1,
                    "action": action,
                    "mode": "SupervisedLive",
                    "submission_requests": 0,
                    "cancellation_requests": 0,
                    "trading_authorized": False,
                }).encode()
            )

            return subprocess.CompletedProcess(
                command,
                code,
            )

        with (
            patch(
                "subprocess.run",
                side_effect=fake,
            ),
            contextlib.redirect_stdout(
                io.StringIO()
            ),
            contextlib.redirect_stderr(
                io.StringIO()
            ),
        ):
            status = runner.main([
                action,
                str(self.attempt),
                *extra,
            ])

        return status, calls

    def test_inspect_does_not_load_credentials(self):
        self.env.unlink()

        code, calls = self.invoke(
            "inspect"
        )

        self.assertEqual(code, 0)

        self.assertEqual(
            len(calls),
            1,
        )

        self.assertNotIn(
            "--features",
            calls[0],
        )

        self.assertNotIn(
            str(self.env),
            calls[0],
        )

    def test_capture_is_single_read_action_and_retains_evidence(self):
        code, calls = self.invoke(
            "capture"
        )

        self.assertEqual(code, 0)

        self.assertEqual(
            len(calls),
            1,
        )

        self.assertIn(
            "live-trading",
            calls[0],
        )

        output = Path(
            calls[0][-1]
        )

        self.assertTrue(
            output.is_file()
        )

        self.assertNotEqual(
            output.parent,
            self.claims,
        )

        self.assertEqual(
            manifests.verify(output.parent)["exit_code"],
            0,
        )

    def test_nonzero_is_retained_without_retry(self):
        code, calls = self.invoke(
            "observe",
            code=1,
        )

        self.assertEqual(
            code,
            1,
        )

        self.assertEqual(
            len(calls),
            1,
        )

        runs = list(
            paths.report_root(self.root).iterdir()
        )

        self.assertEqual(
            len(runs),
            1,
        )

        self.assertEqual(
            manifests.verify(runs[0])["exit_code"],
            1,
        )

    def test_symlink_attempt_refused(self):
        target = self.attempt

        alias = self.claims / (
            "b" * 64 + ".attempt.json"
        )

        alias.symlink_to(target)

        with self.assertRaises(ValueError):
            paths.live_target(
                self.root,
                alias,
            )

    def test_tracked_credentials_refused(self):
        subprocess.run(
            [
                "git",
                "add",
                "-f",
                ".env_dev",
            ],
            check=True,
        )

        with self.assertRaises(ValueError):
            self.invoke(
                "observe"
            )

    def test_wrong_permissions_refused(self):
        self.env.chmod(0o644)

        with self.assertRaises(ValueError):
            self.invoke(
                "capture"
            )


if __name__ == "__main__":
    unittest.main()
