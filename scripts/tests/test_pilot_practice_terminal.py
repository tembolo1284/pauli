"""Exercise the Rust practice prompt on a Unix pseudo-terminal."""

import hashlib
import json
import os
import re
import select
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
CARGO = ["cargo", "run", "--quiet", "--offline", "--locked",
         "-p", "pauli-submit", "--example"]
PRACTICE = [*CARGO, "pilot_practice", "--", "--offline-practice"]


def preview(path, name="demo"):
    fixture = ROOT / "crates/pauli-submit/fixtures/pilot-preview-record.json"
    record = json.loads(fixture.read_text())
    now = (json.loads(path.read_text())["record"]["recorded_at_ms"]
           if path.exists() else time.time_ns() // 1_000_000)
    record["recorded_at_ms"] = now
    record["preview"]["preview_id"] = name
    for key in ("venue_time_ms", "requested_at_ms", "received_at_ms"):
        record["book"][key] = now
    data = json.dumps(record, sort_keys=True, separators=(",", ":")).encode()
    path.write_text(json.dumps({"record": record, "version": 1,
                                "sha256": hashlib.sha256(data).hexdigest()}))


@unittest.skipUnless(hasattr(os, "openpty"), "requires a Unix terminal")
class PracticeTerminal(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        subprocess.run(["cargo", "build", "--offline", "--locked", "-p", "pauli-submit",
                        "--example", "pilot_practice", "--example", "pilot_authorize"],
                       cwd=ROOT, check=True)

    def exercise(self, wrong=False, change=False):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "preview.json"
            preview(path)
            master, slave = os.openpty()
            self.addCleanup(os.close, master)
            self.addCleanup(os.close, slave)
            with subprocess.Popen([*PRACTICE, path], cwd=ROOT, stdin=slave,
                                  stderr=slave, stdout=subprocess.PIPE) as proc:
                try:
                    text = b""
                    while b"Confirmation: " not in text:
                        self.assertTrue(select.select([master], [], [], 60)[0], text)
                        text += os.read(master, 4096)
                    match = re.search(rb"PRACTICE ONE ORDER ([a-f0-9]{64}) WITH CASH CAP 2500 USD CENTS", text)
                    self.assertIsNotNone(match, text)
                    if change:
                        preview(path, "changed")
                    os.write(master, b"WRONG\n" if wrong else match[0] + b"\n")
                    output, _ = proc.communicate(timeout=10)
                finally:
                    if proc.poll() is None:
                        proc.kill()
            self.assertEqual(list(Path(tmp).iterdir()), [path])
            if wrong or change:
                self.assertNotEqual(proc.returncode, 0)
                self.assertFalse(output)
                return
            self.assertEqual(proc.returncode, 0)
            report = json.loads(output)
            self.assertEqual(report["mode"], "offline-practice")
            self.assertEqual(report["review_digest"], match[1].decode())
            self.assertIsNone(report["timing"])
            self.assertFalse(report["live_authorization"])
            self.assertGreater(report["remaining_ms"], 0)

    def test_success(self):
        self.exercise()

    def test_wrong_phrase(self):
        self.exercise(wrong=True)

    def test_changed_preview(self):
        self.exercise(change=True)

    def test_pipes_refused(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "preview.json"
            approval = Path(tmp) / "approved.json"
            preview(path)
            for args in [
                [*PRACTICE, path],
                [*CARGO, "pilot_authorize", "--", "--authorize-budgeted",
                 path, "BTC-USD", "25.00", approval, "test"],
            ]:
                result = subprocess.run(args, cwd=ROOT, input=b"", capture_output=True)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(b"interactive terminal required", result.stderr)
                self.assertFalse(approval.exists())
