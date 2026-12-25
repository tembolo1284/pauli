import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


SCRIPT = (
    Path(__file__).resolve().parents[1]
    / "coinbase_pilot_readonly.sh"
)


@unittest.skipUnless(
    os.name == "posix" and shutil.which("git"),
    "requires Bash and Git",
)
class ReadOnlyPilotTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)

        self.root = Path(temporary.name).resolve()
        self.trace = self.root / "cargo.trace"
        self.credentials = self.root / ".env_dev"

        (self.root / "scripts").mkdir()
        (self.root / "bin").mkdir()

        self.script = (
            self.root / "scripts" / SCRIPT.name
        )

        shutil.copyfile(SCRIPT, self.script)

        common = SCRIPT.with_name("coinbase_pilot_common.sh")
        shutil.copyfile(common, self.script.with_name(common.name))

        subprocess.run(
            ["git", "init", "-q", str(self.root)],
            check=True,
            capture_output=True,
        )

        (self.root / ".gitignore").write_text(
            ".env_dev\n",
            encoding="utf-8",
        )

        self.credentials.write_text(
            "FICTIONAL_TEST_VALUE=not-a-secret\n",
            encoding="utf-8",
        )

        self.credentials.chmod(0o600)

        cargo = self.root / "bin/cargo"

        cargo.write_text(
            '#!/bin/sh\n'
            'printf "%s\\n" "$*" >> "$TRACE"\n'
            'if [ "${FAIL_CARGO:-0}" = 1 ]; '
            'then exit 9; fi\n',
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
            "FAIL_CARGO": "0",
        }

    def run_script(self, *args):
        return subprocess.run(
            ["bash", str(self.script), *args],
            env=self.env,
            capture_output=True,
            text=True,
            check=False,
        )

    def commands(self):
        if not self.trace.exists():
            return []

        return self.trace.read_text().splitlines()

    def assert_no_cargo(self, result):
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.commands(), [])

    def test_default_product_only_uses_read_only_examples(self):
        result = self.run_script()

        self.assertEqual(
            result.returncode,
            0,
            result.stderr,
        )

        self.assertEqual(
            self.commands(),
            [
                "run --offline --locked -p pauli-coinbase "
                "--example public_product -- BTC-USD",
                "run --offline --locked -p pauli-coinbase "
                "--example readonly_accounts -- .env_dev",
            ],
        )

        self.assertIn(
            "not a live-order readiness approval",
            result.stdout,
        )

        self.assertNotIn(
            "not-a-secret",
            result.stdout + result.stderr,
        )

    def test_eth_product(self):
        result = self.run_script("ETH-USD")

        self.assertEqual(
            result.returncode,
            0,
            result.stderr,
        )

        self.assertTrue(
            self.commands()[0].endswith("-- ETH-USD")
        )

    def test_unapproved_product_and_extra_arguments(self):
        self.assert_no_cargo(
            self.run_script("SOL-USD")
        )

        self.assert_no_cargo(
            self.run_script("BTC-USD", "extra")
        )

    def test_missing_credentials(self):
        self.credentials.unlink()

        self.assert_no_cargo(self.run_script())

    def test_symlink_credentials(self):
        self.credentials.unlink()

        target = self.root / "other-file"
        target.write_text("fictional")

        self.credentials.symlink_to(target)

        self.assert_no_cargo(self.run_script())

    def test_tracked_credentials(self):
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

        self.assert_no_cargo(self.run_script())

    def test_credentials_not_ignored(self):
        (self.root / ".gitignore").write_text("")

        self.assert_no_cargo(self.run_script())

    def test_unsafe_permissions(self):
        self.credentials.chmod(0o644)

        self.assert_no_cargo(self.run_script())

    def test_failed_product_observation_stops_sequence(self):
        self.env["FAIL_CARGO"] = "1"

        result = self.run_script()

        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(len(self.commands()), 1)

        self.assertNotIn(
            "observations complete",
            result.stdout,
        )


if __name__ == "__main__":
    unittest.main()
