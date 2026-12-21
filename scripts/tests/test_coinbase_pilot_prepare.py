import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


SCRIPTS = Path(__file__).resolve().parents[1]


@unittest.skipUnless(
    os.name == "posix" and shutil.which("git"),
    "requires the Linux shell laboratory and Git",
)
class PilotPreparationTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()

        self.addCleanup(temp.cleanup)

        self.root = Path(temp.name)
        self.trace = self.root / "cargo.trace"

        (self.root / "scripts").mkdir()
        (self.root / "bin").mkdir()

        for name in (
            "coinbase_pilot_common.sh",
            "coinbase_pilot_key_check.sh",
            "coinbase_pilot_prepare.sh",
        ):
            shutil.copyfile(
                SCRIPTS / name,
                self.root / "scripts" / name,
            )

        subprocess.run(
            [
                "git",
                "init",
                "-q",
                str(self.root),
            ],
            check=True,
            capture_output=True,
        )

        (self.root / ".gitignore").write_text(
            ".env_dev\n/artifacts/\n",
            encoding="utf-8",
        )

        credential = self.root / ".env_dev"

        credential.write_text(
            "FICTIONAL_TEST_VALUE=not-a-secret\n",
            encoding="utf-8",
        )

        credential.chmod(0o600)

        cargo = self.root / "bin/cargo"

        cargo.write_text(
            '#!/bin/sh\n'
            'printf "%s\\n" "$*" >> "$TRACE"\n'
            '[ "$1" != "build" ] || exit 0\n'
            'case "$*" in\n'
            '  *"--example market_preview"*)\n'
            '    [ "$FAIL_STAGE" != "preview" ] || exit 7\n'
            '    for last do :; done\n'
            '    [ "$FAIL_STAGE" = "missing" ] '
            '|| printf "{}" > "$last"\n'
            '    ;;\n'
            '  *"--example pilot_authorize"*)\n'
            '    [ "$FAIL_STAGE" != "approve" ] || exit 8\n'
            '    last=\n'
            '    previous=\n'
            '    for argument do '
            'previous="$last"; last="$argument"; done\n'
            '    printf "{}" > "$previous"\n'
            '    ;;\n'
            '  *"--example live_key_check"*)\n'
            '    [ "$FAIL_STAGE" != "key" ] || exit 9\n'
            '    printf "Trading key verified\\n"\n'
            '    ;;\n'
            '  *) exit 90 ;;\n'
            'esac\n',
            encoding="utf-8",
        )

        cargo.chmod(0o700)

        self.env = {
            **os.environ,
            "PATH": (
                str(self.root / "bin")
                + os.pathsep
                + os.environ["PATH"]
            ),
            "TRACE": str(self.trace),
            "FAIL_STAGE": "",
        }

    def invoke(self, name, *args):
        return subprocess.run(
            [
                "bash",
                str(self.root / "scripts" / name),
                *args,
            ],
            env=self.env,
            capture_output=True,
            text=True,
            check=False,
        )

    def prepare(
        self,
        product="BTC-USD",
        budget="25.00",
    ):
        return self.invoke(
            "coinbase_pilot_prepare.sh",
            "--authorize-only",
            product,
            budget,
            "fictional-operator",
        )

    def key_check(self):
        return self.invoke(
            "coinbase_pilot_key_check.sh"
        )

    def commands(self):
        if not self.trace.exists():
            return []

        return self.trace.read_text().splitlines()

    def runs(self):
        return sorted(
            (
                self.root
                / "artifacts/coinbase-pilot-prepare"
            ).glob("run-*")
        )

    def test_preparation_never_invokes_submission(self):
        result = self.prepare()

        self.assertEqual(
            result.returncode,
            0,
            result.stderr,
        )

        commands = self.commands()

        self.assertEqual(len(commands), 4)

        self.assertTrue(
            commands[0].startswith("build ")
        )

        self.assertTrue(
            commands[1].startswith("build ")
        )

        self.assertIn(
            "--example market_preview",
            commands[2],
        )

        self.assertIn(
            "--example pilot_authorize",
            commands[3],
        )

        self.assertIn(
            "--authorize-budgeted",
            commands[3],
        )

        self.assertFalse(
            any(
                command.startswith("run ")
                and "--example pilot_submit" in command
                for command in commands
            )
        )

        self.assertEqual(len(self.runs()), 1)

        self.assertEqual(
            (
                self.runs()[0] / "result.txt"
            ).read_text(),
            "approval-created\n",
        )

    def test_key_check_is_read_only(self):
        result = self.key_check()

        self.assertEqual(
            result.returncode,
            0,
            result.stderr,
        )

        self.assertEqual(
            self.commands(),
            [
                "run --offline --locked "
                "-p pauli-submit --features live-trading "
                "--example live_key_check -- .env_dev"
            ],
        )

        self.assertNotIn(
            "not-a-secret",
            result.stdout + result.stderr,
        )

    def test_invalid_budget_and_product_block_before_cargo(self):
        for budget in (
            "0",
            "25.01",
            "-1",
            "1e1",
            "2.001",
        ):
            with self.subTest(budget=budget):
                self.assertNotEqual(
                    self.prepare(
                        budget=budget,
                    ).returncode,
                    0,
                )

        self.assertNotEqual(
            self.prepare(
                product="SOL-USD",
            ).returncode,
            0,
        )

        self.assertEqual(
            self.commands(),
            [],
        )

    def test_explicit_preparation_mode_required(self):
        result = self.invoke(
            "coinbase_pilot_prepare.sh",
            "BTC-USD",
            "25.00",
            "operator",
        )

        self.assertNotEqual(
            result.returncode,
            0,
        )

        self.assertEqual(
            self.commands(),
            [],
        )

    def test_tracked_credentials_block_both_commands(self):
        subprocess.run(
            [
                "git",
                "-C",
                str(self.root),
                "add",
                "-f",
                ".env_dev",
            ],
            check=True,
            capture_output=True,
        )

        self.assertNotEqual(
            self.key_check().returncode,
            0,
        )

        self.assertNotEqual(
            self.prepare().returncode,
            0,
        )

        self.assertEqual(
            self.commands(),
            [],
        )

    def test_preview_failure_stops_before_approval(self):
        self.env["FAIL_STAGE"] = "preview"

        self.assertNotEqual(
            self.prepare().returncode,
            0,
        )

        self.assertEqual(
            len(self.commands()),
            3,
        )

        self.assertFalse(
            (
                self.runs()[0] / "approved.json"
            ).exists()
        )

    def test_missing_preview_stops_before_approval(self):
        self.env["FAIL_STAGE"] = "missing"

        self.assertNotEqual(
            self.prepare().returncode,
            0,
        )

        self.assertEqual(
            len(self.commands()),
            3,
        )

    def test_refused_approval_never_retries(self):
        self.env["FAIL_STAGE"] = "approve"

        self.assertNotEqual(
            self.prepare().returncode,
            0,
        )

        self.assertEqual(
            len(self.commands()),
            4,
        )

        self.assertFalse(
            (
                self.runs()[0] / "result.txt"
            ).exists()
        )

    def test_failed_key_check_does_not_report_success(self):
        self.env["FAIL_STAGE"] = "key"

        result = self.key_check()

        self.assertNotEqual(
            result.returncode,
            0,
        )

        self.assertNotIn(
            "VERIFICATION COMPLETE",
            result.stdout,
        )

        self.assertEqual(
            len(self.commands()),
            1,
        )


if __name__ == "__main__":
    unittest.main()
