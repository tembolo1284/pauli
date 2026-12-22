"""Offline tests for durable diagnostic integrity."""

import json
import sys
import tempfile
import unittest
from pathlib import Path


sys.path.insert(
    0,
    str(Path(__file__).resolve().parents[1]),
)

import pilot_posttrade_manifest as manifest


class ManifestTests(unittest.TestCase):

    def setUp(self):
        scratch = tempfile.TemporaryDirectory()

        self.addCleanup(
            scratch.cleanup
        )

        self.run = Path(
            scratch.name
        )

        (
            self.run / "stdout.json"
        ).write_text("{}")

        (
            self.run / "stderr.log"
        ).write_text("")

    def test_round_trip_and_no_overwrite(self):
        expected = manifest.seal(
            self.run,
            "inspect",
            0,
        )

        self.assertEqual(
            expected,
            manifest.verify(self.run),
        )

        with self.assertRaises(FileExistsError):
            manifest.seal(
                self.run,
                "inspect",
                0,
            )

    def test_modified_output_fails(self):
        manifest.seal(
            self.run,
            "inspect",
            0,
        )

        (
            self.run / "stdout.json"
        ).write_text(
            '{"changed": true}'
        )

        with self.assertRaises(ValueError):
            manifest.verify(
                self.run
            )

    def test_missing_output_fails(self):
        manifest.seal(
            self.run,
            "inspect",
            0,
        )

        (
            self.run / "stderr.log"
        ).unlink()

        with self.assertRaises(ValueError):
            manifest.verify(
                self.run
            )

    def test_symlink_fails(self):
        target = (
            self.run / "stderr.log"
        )

        target.unlink()

        target.symlink_to(
            "stdout.json"
        )

        with self.assertRaises(ValueError):
            manifest.seal(
                self.run,
                "inspect",
                0,
            )

    def test_manifest_cannot_claim_authority(self):
        manifest.seal(
            self.run,
            "inspect",
            0,
        )

        target = (
            self.run / "manifest.json"
        )

        record = json.loads(
            target.read_text()
        )

        record["authorizes_trading"] = True

        target.write_text(
            json.dumps(record)
        )

        with self.assertRaises(ValueError):
            manifest.verify(
                self.run
            )


if __name__ == "__main__":
    unittest.main()
