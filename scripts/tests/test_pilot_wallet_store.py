import json
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import pilot_wallet_store as store


class WalletStore(unittest.TestCase):
    def test_create_once_and_detect_corruption(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "before.json"
            store.save(path, {"held": "0"})
            with self.assertRaises(FileExistsError):
                store.save(path, {})
            record = json.loads(path.read_text())
            record["body"]["held"] = "1"
            path.write_text(json.dumps(record))
            with self.assertRaises(ValueError):
                store.load(path)

    def test_review_persisted_and_replayed(self):
        with tempfile.TemporaryDirectory() as tmp:
            result = {"wallet": {"status": "review"}}
            for verify in (False, True):
                self.assertEqual(store.publish(Path(tmp), result, {}, {}, verify), 3)
            with self.assertRaises(ValueError):
                store.publish(Path(tmp), result, {}, {"changed": True}, True)
