"""Local fixtures only. The failure test replaces Cargo with a stub."""
import io
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import coinbase_pilot_clock as clock
import coinbase_pilot_wallet as wallet
import pilot_preview_diagnostic as diag


class ClockTests(unittest.TestCase):
    def observe(self, *samples):
        rows = iter([(0, 0, 0, 0), *samples])
        return clock.monitor(1, lambda: next(rows), lambda _: None)

    def test_raw_is_context_only(self):
        r = self.observe((10**9, 10**9, 10**9, 800_000_000))
        self.assertFalse(r["review_required"])
        self.assertFalse(r["live_authorization"])
        self.assertEqual(r["monotonic_minus_raw_ms"], 200)

    def test_hidden_rollback(self):
        r = self.observe((39_000_000, 10**9, 10**9, 10**9))
        self.assertEqual(r["max_step_difference_ms"], 961)
        self.assertTrue(r["review_required"])

    def test_small_reversal_stops_observation(self):
        r = self.observe((5, 5, 5, 5), (4, 6, 6, 6))
        self.assertEqual(r["reversals"], ["wall"])
        self.assertTrue(r["review_required"])

    def test_cumulative_difference(self):
        r = self.observe((560_000_000, 500_000_000, 500_000_000, 500_000_000),
                         (1_120_000_000, 10**9, 10**9, 10**9))
        self.assertEqual(r["max_step_difference_ms"], 60)
        self.assertTrue(r["review_required"])


class PreviewTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.path = self.root / "preview.json"

    def write(self, passed=False, errors=None, warnings=None, preview_id="private-id"):
        record = {
            "order_payload": {"product_id": "BTC-USD"},
            "local_preflight_passed": passed,
            "preview": {"errs": errors or [], "warning": warnings or [],
                        "preview_id": preview_id},
        }
        self.path.write_text(json.dumps({
            "version": 1, "record": record, "sha256": diag.checksum(record)
        }))

    def test_post_only_and_redaction(self):
        self.write(errors=[diag.POST_ONLY, "private-error"])
        report = diag.summary(self.path)
        self.assertIn(diag.POST_ONLY, report)
        self.assertNotIn("private", report)

    def test_other_causes(self):
        self.write(warnings=["private-warning"])
        self.assertIn("warnings=1", diag.summary(self.path))
        self.write(preview_id=" ")
        self.assertIn("id_present=False", diag.summary(self.path))
        self.write()
        self.assertIn("local, market or cost", diag.summary(self.path))
        self.write(passed=True)
        self.assertIn("saved checks passed", diag.summary(self.path))

    def test_invalid_evidence(self):
        self.assertIn("unavailable", diag.describe(self.path))
        self.write()
        self.path.write_text(self.path.read_text().replace("BTC-USD", "ETH-USD"))
        self.assertIn("unavailable", diag.describe(self.path))
        self.path.write_bytes(b"x" * 1_048_577)
        self.assertIn("unavailable", diag.describe(self.path))

    def test_never_retry_or_capture_after_rejection(self):
        self.write(errors=[diag.POST_ONLY])
        for name in ("claims", "locks"):
            (self.root / "artifacts/coinbase-live" / name).mkdir(parents=True)
        failure = subprocess.CalledProcessError(1, ["mock-preview"])
        with patch.object(wallet, "ROOT", self.root), \
             patch.object(wallet.paths, "credentials", return_value="unused"), \
             patch.object(wallet.paths, "require_ignored"), \
             patch.object(wallet.dirs, "new_run", return_value=self.root), \
             patch.object(wallet, "cargo", side_effect=[b"", b"", failure]) as cargo, \
             patch.object(wallet, "invoke") as invoke, \
             patch("sys.stdout", io.StringIO()), patch("sys.stderr", io.StringIO()) as err:
            with self.assertRaises(subprocess.CalledProcessError) as caught:
                wallet.start()
            self.assertIs(caught.exception, failure)
            self.assertEqual(cargo.call_count, 3)
            invoke.assert_not_called()
            self.assertIn(diag.POST_ONLY, err.getvalue())
