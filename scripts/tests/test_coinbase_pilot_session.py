"""Dispatch tests. The session executable is always mocked."""
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import coinbase_pilot_session as session


class Sessions(unittest.TestCase):
    def use(self, patcher):
        self.addCleanup(patcher.stop)
        return patcher.start()

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        root = Path(temp.name).resolve()
        self.run_dir = root / "artifacts/coinbase-pilot-wallet/run-test"
        self.run_dir.mkdir(parents=True)
        for name in ("claims", "locks"):
            (root / "artifacts/coinbase-live" / name).mkdir(parents=True)
        w = session.wallet
        self.use(patch.object(w, "ROOT", root))
        self.use(patch.object(w.paths, "require_ignored"))
        self.use(patch.object(w.paths, "credentials"))
        self.use(patch.object(sys.stdin, "isatty", return_value=True))
        self.use(patch.object(sys.stdout, "isatty", return_value=True))
        self.use(patch("builtins.print"))
        self.build = self.use(patch.object(w, "cargo"))
        self.start = self.use(patch.object(w, "start", return_value=self.run_dir))
        self.call = self.use(patch.object(subprocess, "run"))

    def test_practice(self):
        session.main(["practice"])
        self.start.assert_called_once()
        self.call.assert_called_once()
        self.assertEqual(self.call.call_args.args[0][-3:], ["--", "practice", "run-test"])

    def test_authorization_stops(self):
        session.main(["authorize-only", "test"])
        self.start.assert_called_once()
        self.call.assert_called_once()
        self.assertEqual(self.call.call_args.args[0][-3:], ["authorize-only", "run-test", "test"])

    def test_no_retry_or_new_preview_on_send_failure(self):
        (self.run_dir / "decision.json").touch()
        self.call.side_effect = subprocess.CalledProcessError(1, "mock")
        with self.assertRaises(subprocess.CalledProcessError):
            session.main(["send-once", "run-test"])
        self.call.assert_called_once()
        self.build.assert_not_called()
        self.start.assert_not_called()

    def test_refuse_reuse_and_bad_arguments(self):
        (self.run_dir / "decision.json").touch()
        for name in ("practice.json", "approved.json", "attempt.json"):
            flag = self.run_dir / name
            flag.touch()
            with self.assertRaises(ValueError):
                session.main(["send-once", "run-test"])
            flag.unlink()
        for args in ([], ["practice", "run-test"], ["send-once", "../run-test"],
                     ["authorize-only", "bad label"], ["send-once"]):
            with self.assertRaises(ValueError):
                session.main(args)
        self.call.assert_not_called()

    def test_failed_baseline_stops(self):
        self.start.side_effect = subprocess.CalledProcessError(1, "mock")
        with self.assertRaises(subprocess.CalledProcessError):
            session.main(["authorize-only", "test"])
        self.call.assert_not_called()

    def test_split_commands(self):
        session.main(["practice-start"])
        self.assertEqual(self.call.call_args.args[0][-2:], ["practice-start", "run-test"])
        (self.run_dir / "practice-handoff.json").touch()
        session.main(["practice-finish", "run-test"])
        self.assertEqual(self.call.call_args.args[0][-2:], ["practice-finish", "run-test"])
        self.assertEqual(self.call.call_count, 2)
        self.build.assert_called_once()
        self.start.assert_called_once()

    def test_split_rejects_mixed_and_consumed_runs(self):
        (self.run_dir / "practice-handoff.json").touch()
        for name in ("decision.json", "practice-resume.json", "practice.json",
                     "approved.json", "attempt.json"):
            flag = self.run_dir / name
            flag.touch()
            with self.assertRaises(ValueError):
                session.main(["practice-finish", "run-test"])
            if name == "decision.json":
                with self.assertRaises(ValueError):
                    session.main(["send-once", "run-test"])
            flag.unlink()
        self.call.assert_not_called()
        self.start.assert_not_called()

    def test_split_invalid_arguments(self):
        for args in (["practice-start", "run-test"], ["practice-finish"],
                     ["practice-finish", "../run-test"], ["practice-finish", "run-test", "x"]):
            with self.assertRaises(ValueError):
                session.main(args)
        self.start.assert_not_called()
        self.call.assert_not_called()
