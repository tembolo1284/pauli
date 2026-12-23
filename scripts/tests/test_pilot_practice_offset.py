"""Offline routing tests. No credentials, signing or network."""
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import coinbase_pilot_session as session


class PracticeOffset(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        for sub in ("claims", "locks"):
            (self.root / "artifacts/coinbase-live" / sub).mkdir(parents=True)
        w = session.wallet
        for target, name, value in (
            (w, "ROOT", self.root),
            (w.paths, "credentials", lambda root: root / "unused"),
            (w.paths, "require_ignored", lambda *_: None),
            (sys.stdin, "isatty", lambda: True),
            (sys.stdout, "isatty", lambda: True),
        ):
            mock = patch.object(target, name, value)
            mock.start()
            self.addCleanup(mock.stop)

    def test_only_first_preview_receives_offset(self):
        w = session.wallet
        previews = []

        def fake(action, target, *args):
            if action == "run":
                self.assertEqual(target, w.MARKET)
                previews.append(args)
                args[5].write_text("{}")
            return b""

        balance = {"available": "0", "held": "0"}
        with patch.object(w, "cargo", fake), patch("builtins.print"), \
             patch.object(w, "invoke", return_value={"usd": balance, "btc": balance}), \
             patch.object(session.subprocess, "run") as call:
            session.main(["practice-start", "--offset-bps", "15"])
            self.assertEqual(len(previews), 1)
            self.assertEqual(previews[0][2:5], ("BTC-USD", "--budget-usd", "25.00"))
            self.assertEqual(previews[0][6:], ("--offset-bps", "15"))
            run = previews[0][5].parent
            self.assertEqual(call.call_args.args[0][-3:], ["--", "practice-start", run.name])
            (run / "practice-handoff.json").touch()
            session.main(["practice-finish", run.name])
            self.assertEqual(call.call_args.args[0][-3:], ["--", "practice-finish", run.name])
            self.assertEqual(len(previews), 1)

    def test_invalid_and_live_requests_stop_before_build(self):
        with patch.object(session.wallet, "cargo") as cargo, \
             patch.object(session.subprocess, "run") as call:
            for args in [
                ["authorize-only", "label", "--offset-bps", "15"],
                ["send-once", "run-test", "--offset-bps", "15"],
                ["practice-finish", "run-test", "--offset-bps", "15"],
                *[["practice-start", "--offset-bps", x] for x in ("4", "51", "1.5", "-5")],
            ]:
                with self.assertRaises(ValueError):
                    session.main(args)
            cargo.assert_not_called()
            call.assert_not_called()

    def test_default_routes_use_original_wallet_defaults(self):
        w = session.wallet
        with patch.object(w, "cargo"), patch("builtins.print"), \
             patch.object(w, "start", return_value=self.root / "run-test") as start, \
             patch.object(session.subprocess, "run"):
            for args in (["practice-start"], ["practice"], ["authorize-only", "test"]):
                start.reset_mock()
                session.main(args)
                start.assert_called_once_with()
