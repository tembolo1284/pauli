import json
import os
import subprocess
import sys
import tempfile
import unittest

from pathlib import Path


sys.path.insert(
    0,
    str(
        Path(__file__).resolve().parents[1]
    ),
)

from pauli_execution_export import (
    canonical,
    digest,
)

from pauli_replay_fixtures import (
    FIXTURE,
    ROOT,
)

from pauli_replay_publication import read_receipt

from pauli_replay_receipt import MAX_RECEIPT_BYTES


class ReplayCliTests(unittest.TestCase):

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()

        self.addCleanup(self.temp.cleanup)

        self.root = Path(self.temp.name)

        self.path = self.root / "receipt.json"

    def invoke(
        self,
        command,
        *files,
        receipt=None,
    ):
        return subprocess.run(
            [
                sys.executable,
                str(
                    ROOT
                    / "scripts/replay_execution_exports.py"
                ),
                command,
                "--mode",
                "OfflineOnly",
                "--portfolio-id",
                "paper-portfolio-001",
                "--product-id",
                "BTC-USD",
                "--receipt",
                str(receipt or self.path),
                *map(str, files),
            ],
            capture_output=True,
            text=True,
            check=False,
            timeout=15,
        )

    def test_publish_verify_and_refuse_overwrite(self):
        result = self.invoke(
            "build",
            FIXTURE,
        )

        self.assertEqual(
            result.returncode,
            0,
            result.stderr,
        )

        data = self.path.read_bytes()

        self.assertEqual(
            self.path.stat().st_mode & 0o777,
            0o600,
        )

        self.assertEqual(
            self.invoke(
                "verify",
                FIXTURE,
                FIXTURE,
            ).returncode,
            0,
        )

        self.assertNotEqual(
            self.invoke(
                "build",
                FIXTURE,
            ).returncode,
            0,
        )

        self.assertEqual(
            self.path.read_bytes(),
            data,
        )

        self.assertEqual(
            list(self.root.iterdir()),
            [self.path],
        )

    def test_invalid_input_never_publishes(self):
        result = self.invoke(
            "build",
            self.root / "missing.json",
        )

        self.assertNotEqual(
            result.returncode,
            0,
        )

        self.assertFalse(
            self.path.exists()
        )

    def test_rehashed_authority_change_refused(self):
        self.assertEqual(
            self.invoke(
                "build",
                FIXTURE,
            ).returncode,
            0,
        )

        obj = json.loads(
            self.path.read_bytes()
        )

        obj["body"]["accounting_posted"] = True

        obj["body_sha256"] = digest(
            obj["body"]
        )

        self.path.write_bytes(
            canonical(obj) + b"\n"
        )

        result = self.invoke(
            "verify",
            FIXTURE,
        )

        self.assertNotEqual(
            result.returncode,
            0,
        )

        self.assertIn(
            "reconstructed export evidence",
            result.stderr,
        )

    def test_symlink_receipt_refused_without_overwrite(self):
        target = self.root / "target.json"

        target.write_bytes(b"original")

        self.path.symlink_to(target)

        self.assertNotEqual(
            self.invoke(
                "build",
                FIXTURE,
            ).returncode,
            0,
        )

        self.assertNotEqual(
            self.invoke(
                "verify",
                FIXTURE,
            ).returncode,
            0,
        )

        self.assertEqual(
            target.read_bytes(),
            b"original",
        )

    def test_oversized_receipt_refused(self):
        with self.path.open("wb") as handle:
            handle.truncate(
                MAX_RECEIPT_BYTES + 1
            )

        with self.assertRaises(ValueError):
            read_receipt(self.path)

    @unittest.skipUnless(
        hasattr(os, "mkfifo"),
        "requires POSIX",
    )
    def test_fifo_refused_without_blocking(self):
        os.mkfifo(self.path)

        with self.assertRaises(ValueError):
            read_receipt(self.path)
