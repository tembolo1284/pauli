"""Replay the budgeted drill through the real Rust completion verifier."""
import json
import subprocess
from unittest.mock import patch
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import coinbase_pilot_wallet as wallet


class WalletReplay(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(tmp.cleanup)
        cls.states = Path(tmp.name) / "states"
        wallet.cargo("run", ["-p", "pauli-submit", "--example", "pilot_drill"],
                     "--", "--offline", cls.states)

    def check(self, case, change=None):
        state = self.states / case
        attempt, = (state / "claims").glob("*.attempt.json")
        p = json.loads(attempt.read_text())["approved_plan"]["plan"]
        key = dict(source="fixture", portfolio=p["evidence_record"]["order_payload"]["retail_portfolio_id"],
                   client="demo-client-1", product="BTC-USD", cap_cents=2500,
                   preview_sha256=p["evidence_sha256"], preview_ms=1000)

        def snap(phase, start, usd, btc):
            return dict(binding=key.copy(), phase=phase, start_ms=start, end_ms=start+10,
                        usd=dict(account_hash="a"*64, available=usd, held="0"),
                        btc=dict(account_hash="b"*64, available=btc, held="0"))

        before = snap("before", 1100, "50", "0")
        after = snap("after", 201000, "37.62205", "0.01")
        if change:
            change(before, after)
        with tempfile.TemporaryDirectory() as tmp:
            first, last = Path(tmp)/"before.json", Path(tmp)/"after.json"
            wallet.store.save(first, before)
            wallet.store.save(last, after)
            args = ("drill", attempt, state/"locks", first, last)
            result = wallet.invoke(*args)
            self.assertEqual(result, wallet.invoke(*args))
            return result["wallet"]

    def test_partial_fills_and_recovered_identity(self):
        for case in ("complete", "cancel", "lost-reply", "timeout"):
            result = self.check(case)
            self.assertEqual(result["status"], "matched")
            self.assertEqual(result["usd"]["observed"], "-12.37795")
            self.assertEqual(result["btc"]["expected"], "0.01")

    def test_unexplained_movement(self):
        result = self.check("complete", lambda b, a: a["btc"].update(available="0.00999999"))
        self.assertEqual(result["status"], "review")
        self.assertEqual(result["btc"]["unexplained"], "-0.00000001")

    def test_invalid_pair(self):
        for change in (
            lambda b, a: b.update(end_ms=2100),
            lambda b, a: a.update(start_ms=200200),
            lambda b, a: a["binding"].update(portfolio="other"),
            lambda b, a: b["binding"].update(source="view-only"),
            lambda b, a: a["usd"].update(account_hash="c"*64),
        ):
            original = subprocess.run
            with patch.object(subprocess, "run",
                              side_effect=lambda *a, **kw: original(*a, stderr=subprocess.PIPE, **kw)):
                with self.assertRaises(subprocess.CalledProcessError) as error:
                    self.check("complete", change)
            self.assertIn(b"Error:", error.exception.stderr)
