import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


SCRIPT = (
    Path(__file__).resolve().parents[1]
    / "coinbase_pilot_rehearsal.sh"
)


@unittest.skipUnless(
    os.name == "posix" and shutil.which("git"),
    "requires Bash and Git",
)
class PilotRehearsalTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)

        self.root = Path(temporary.name).resolve()
        self.trace = self.root / "cargo.trace"

        for name in (
            "scripts",
            "bin",
            "claims",
            "locks",
        ):
            (self.root / name).mkdir()

        self.script = (
            self.root / "scripts" / SCRIPT.name
        )

        shutil.copyfile(
            SCRIPT,
            self.script,
        )

        common = SCRIPT.with_name("coinbase_pilot_common.sh")
        shutil.copyfile(common, self.script.with_name(common.name))

        subprocess.run(
            ["git", "init", "-q", str(self.root)],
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
            'if [ "$1" = "build" ]; then exit 0; fi\n'
            'case "$*" in\n'
            '  *"--example market_preview"*)\n'
            '    [ "${FAIL_STAGE:-}" != "preview" ] || exit 7\n'
            '    for last do :; done\n'
            '    [ "${FAIL_STAGE:-}" = "missing" ] '
            '|| printf "{}" > "$last"\n'
            '    ;;\n'
            '  *"--example pilot_review"*)\n'
            '    [ "${FAIL_STAGE:-}" != "rehearsal" ] || exit 8\n'
            '    printf "{\\"submission_requests\\":0}\\n"\n'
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

    def run_script(
        self,
        product="BTC-USD",
        budget="25.00",
        claims="claims",
        locks="locks",
    ):
        return subprocess.run(
            [
                "bash",
                str(self.script),
                product,
                budget,
                claims,
                locks,
            ],
            env=self.env,
            capture_output=True,
            text=True,
            check=False,
        )

    def commands(self):
        if not self.trace.exists():
            return []

        return self.trace.read_text().splitlines()

    def runs(self):
        return sorted(
            (
                self.root
                / "artifacts/coinbase-pilot-rehearsal"
            ).glob("run-*")
        )

    def assert_no_cargo(self, result):
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.commands(), [])

    def test_only_prebuild_preview_and_rehearsal_are_invoked(self):
        result = self.run_script()

        self.assertEqual(
            result.returncode,
            0,
            result.stderr,
        )

        commands = self.commands()

        self.assertEqual(len(commands), 4)

        self.assertTrue(
            commands[0].startswith(
                "build --offline --locked"
            )
        )

        self.assertTrue(
            commands[1].startswith(
                "build --offline --locked"
            )
        )

        self.assertIn(
            "--example market_preview",
            commands[2],
        )

        self.assertIn(
            "--budget-usd 25.00",
            commands[2],
        )

        self.assertIn(
            "--example pilot_review",
            commands[3],
        )

        self.assertIn(
            "--rehearse",
            commands[3],
        )

        self.assertNotIn(
            "submit_approved",
            "\n".join(commands),
        )

        self.assertNotIn(
            "operator_plan",
            "\n".join(commands),
        )

        self.assertEqual(len(self.runs()), 1)

        self.assertEqual(
            (
                self.runs()[0] / "result.txt"
            ).read_text(),
            "passed\n",
        )

        self.assertEqual(
            list(
                (self.root / "claims").iterdir()
            ),
            [],
        )

    def test_invalid_budgets_stop_before_cargo(self):
        for budget in (
            "0",
            "25.01",
            "1.001",
            "-1",
            "1e1",
        ):
            with self.subTest(budget=budget):
                self.assert_no_cargo(
                    self.run_script(budget=budget)
                )

    def test_invalid_product_stops_before_cargo(self):
        self.assert_no_cargo(
            self.run_script(product="SOL-USD")
        )

    def test_missing_state_directory_is_not_created(self):
        self.assert_no_cargo(
            self.run_script(claims="missing")
        )

        self.assertFalse(
            (self.root / "missing").exists()
        )

    def test_same_state_directory_is_refused(self):
        self.assert_no_cargo(
            self.run_script(locks="claims")
        )

    def test_tracked_credentials_are_refused(self):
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

        self.assert_no_cargo(
            self.run_script()
        )

    def test_redirected_and_parent_paths_stop_before_cargo(self):
        (self.root / "alias").symlink_to(self.root, target_is_directory=True)
        for bad in ("alias/claims", "locks/../claims", "claims\n"):
            with self.subTest(claims=bad):
                self.assert_no_cargo(self.run_script(claims=bad))

    def test_private_path_and_safe_modes_need_no_gnu_utilities(self):
        for name in ("realpath", "stat"):
            tool = self.root / "bin" / name
            tool.write_text("#!/bin/sh\nexit 96\n")
            tool.chmod(0o700)
        (self.root / ".env_dev").chmod(0o400)
        (self.root / "my claims").mkdir()
        result = self.run_script(claims="my claims")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("not-a-secret", result.stdout + result.stderr)

    def test_bad_modes_block_rehearsal(self):
        for mode in (0o640, 0o666, 0o700, 0o1600):
            (self.root / ".env_dev").chmod(mode)
            self.assert_no_cargo(self.run_script())

    def test_preview_failure_never_runs_rehearsal(self):
        self.env["FAIL_STAGE"] = "preview"

        result = self.run_script()

        self.assertNotEqual(
            result.returncode,
            0,
        )

        self.assertEqual(
            len(self.commands()),
            3,
        )

        self.assertFalse(
            (
                self.runs()[0] / "result.txt"
            ).exists()
        )

    def test_missing_preview_evidence_stops_rehearsal(self):
        self.env["FAIL_STAGE"] = "missing"

        result = self.run_script()

        self.assertNotEqual(
            result.returncode,
            0,
        )

        self.assertEqual(
            len(self.commands()),
            3,
        )

    def test_failed_rehearsal_does_not_retry(self):
        self.env["FAIL_STAGE"] = "rehearsal"

        result = self.run_script()

        self.assertNotEqual(
            result.returncode,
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


if __name__ == "__main__":
    unittest.main()
