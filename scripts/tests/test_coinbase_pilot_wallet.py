import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import coinbase_pilot_wallet as wallet


class WalletCommands(unittest.TestCase):
    def test_no_order_commands(self):
        for args in ([], ["send"], ["cancel"], ["approve"], ["after", "run"]):
            with self.assertRaises(ValueError):
                wallet.main(args)

    def test_baseline_and_replay_routes(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            state = root / "artifacts/coinbase-live"
            for sub in ("claims", "locks"):
                (state / sub).mkdir(parents=True)
            target = state / "claims" / ("a"*64 + ".attempt.json")
            target.touch()
            calls = []
            balance = {"available": "50", "held": "0"}

            def fake(action, example, *args):
                calls.append((action, example[-1], args[1] if args else ""))
                if action == "build":
                    return b""
                if example == wallet.MARKET:
                    args[-1].write_text("{}")
                    return b""
                if args[1] == "verify":
                    return b'{"wallet":{"status":"matched"}}'
                return wallet.json.dumps(dict(usd=balance, btc=balance)).encode()

            with patch.object(wallet, "ROOT", root), patch.object(wallet, "cargo", fake), \
                 patch.object(wallet.paths, "credentials", return_value=root / "unused") as env, \
                 patch.object(wallet.paths, "require_ignored"), patch("builtins.print"):
                self.assertEqual(wallet.main(["baseline"]), 0)
                run, = (root / "artifacts/coinbase-pilot-wallet").glob("run-*")
                self.assertEqual(wallet.main(["after", run, target]), 0)
                obs, = run.glob("observation-*")
                env.reset_mock()
                self.assertEqual(wallet.main(["verify", obs, target]), 0)
                env.assert_not_called()
                with self.assertRaises(ValueError):
                    wallet.dirs.existing(root, state, False)
            self.assertEqual([op for action, example, op in calls if action == "run"
                              and example == "pilot_wallet"], ["before", "after", "verify", "verify"])
            self.assertEqual({c[1] for c in calls}, {"market_preview", "pilot_wallet"})
