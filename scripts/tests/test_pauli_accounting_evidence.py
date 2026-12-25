"""Native completion/wallet reconstruction plus adversarial candidate checks."""

import copy
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))

from pauli_accounting_candidate import AUTHORITY, build
from pauli_accounting_fixture import make
from pauli_execution_export import canonical, digest
from pauli_replay_model import ReplayScope
from pauli_replay_receipt import receipt_bytes
from pilot_wallet_store import load, save


def run(*args, check=True):
    return subprocess.run(
        args, cwd=ROOT, check=check, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
    )


def native(example, *args, check=True):
    return run(
        "cargo", "run", "--quiet", "--offline", "--locked",
        "-p", "pauli-submit", "--example", example, "--", *map(str, args),
        check=check,
    )


class AccountingEvidence(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(tmp.cleanup)
        cls.root = Path(tmp.name)
        cls.states = cls.root / "states"
        native("pilot_drill", "--offline", cls.states)
        cls.state = cls.states / "complete"
        cls.attempt, = (cls.state / "claims").glob("*.attempt.json")
        cls.locks = cls.state / "locks"
        cls.portfolio, cls.before, cls.after = make(cls.attempt, cls.root / "wallet")
        cls.scope = ReplayScope("OfflineOnly", cls.portfolio, "BTC-USD")
        cls.export = cls.root / "export.json"
        native("execution_export", "export", cls.attempt, cls.locks, cls.export)
        cls.export_data = cls.export.read_bytes()
        cls.replay = cls.root / "replay.json"
        cls.replay_data = receipt_bytes(cls.scope, [cls.export])
        cls.replay.write_bytes(cls.replay_data)
        cls.source_data = native(
            "accounting_source", "OfflineOnly", cls.attempt, cls.locks, cls.before, cls.after,
        ).stdout
        cls.packet = json.loads(cls.source_data)

    def candidate(self, packet=None, export=None, replay=None, scope=None):
        return build(
            scope or self.scope,
            self.export_data if export is None else export,
            self.replay_data if replay is None else replay,
            self.source_data if packet is None else canonical(packet),
        )

    def test_exact_economics_and_repeat(self):
        one = self.candidate()
        self.assertEqual(one, self.candidate())
        body = json.loads(one)["body"]
        self.assertEqual(body["candidate_id"], digest([
            "pauli-accounting-candidate-v1", body["order"]["export_id"],
        ]))
        c = body["comparison"]
        self.assertEqual(c["opening_usd_atoms"], "50000000000000000000")
        self.assertEqual(c["closing_usd_atoms"], "37622050000000000000")
        self.assertEqual(c["observed_usd_delta_atoms"], "-12377950000000000000")
        self.assertEqual(c["observed_btc_delta_atoms"], "10000000000000000")
        self.assertIsNone(c["commission_currency"])
        self.assertIs(c["matched_under_hypothesis"], True)
        self.assertIs(body["posting_authorized"], False)
        for key in AUTHORITY:
            self.assertIs(body[key], False)

    def test_wrong_scope_export_or_replay(self):
        for kwargs in (
            {"scope": ReplayScope("OfflineOnly", "another-portfolio", "BTC-USD")},
            {"scope": ReplayScope("SupervisedLive", self.portfolio, "BTC-USD")},
            {"replay": self.replay_data + b" "},
            {"export": self.export_data.replace(b'"schema"', b'"schema_extra"', 1)},
        ):
            with self.subTest(kwargs=kwargs.keys()), self.assertRaises(ValueError):
                self.candidate(**kwargs)
        p = copy.deepcopy(self.packet)
        p["export"]["body"]["plan_digest"] = "d" * 64
        with self.assertRaises(ValueError):
            self.candidate(packet=p)

    def test_holds_residual_account_binding_and_report_refuse(self):
        for field, change in (
            ("hold", lambda p: p["observations"]["after"]["body"]["usd"].update(held="0.01")),
            ("residual", lambda p: p["observations"]["after"]["body"]["btc"].update(available="0.00999999")),
            ("account", lambda p: p["observations"]["after"]["body"]["usd"].update(account_hash="c"*64)),
            ("binding", lambda p: p["observations"]["before"]["body"]["binding"].update(portfolio="other")),
            ("report", lambda p: p["wallet_report"]["wallet"]["usd"].update(observed="-12.37495")),
            ("authority", lambda p: p["wallet_report"].update(trading_authorized=True)),
            ("timestamp", lambda p: p["observations"]["after"]["body"].update(start_ms=1100)),
        ):
            with self.subTest(field=field), self.assertRaises(ValueError):
                p = copy.deepcopy(self.packet)
                change(p)
                for observation in p["observations"].values():
                    observation["body_sha256"] = digest(observation["body"])
                self.candidate(packet=p)

    def test_native_rejects_duplicate_or_unmatched_snapshot(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "after.json"
            path.write_bytes(self.after.read_bytes().replace(
                b'"version":', b'"version":1,"version":', 1,
            ))
            rejected = native(
                "accounting_source", "OfflineOnly", self.attempt,
                self.locks, self.before, path, check=False,
            )
            self.assertNotEqual(rejected.returncode, 0)
            self.assertIn(b"duplicate field", rejected.stderr)

            path.unlink()
            body = load(self.after)
            body["btc"]["available"] = "0.00999999"
            save(path, body)
            rejected = native(
                "accounting_source", "OfflineOnly", self.attempt,
                self.locks, self.before, path, check=False,
            )
            self.assertNotEqual(rejected.returncode, 0)
            self.assertIn(b"wallet comparison requires review", rejected.stderr)

    def test_recovered_identity_reconstructs(self):
        state = self.states / "lost-reply"
        attempt, = (state / "claims").glob("*.attempt.json")
        _, before, after = make(attempt, self.root / "recovered-wallet")
        export = self.root / "recovered-export.json"
        native("execution_export", "export", attempt, state / "locks", export)
        replay = receipt_bytes(self.scope, [export])
        source = native(
            "accounting_source", "OfflineOnly", attempt, state / "locks", before, after,
        ).stdout
        result = build(self.scope, export.read_bytes(), replay, source)
        self.assertIs(json.loads(result)["body"]["order"]["source"]["identity_recovered"], True)

    def test_cli_no_overwrite_and_verify_after_restart(self):
        with tempfile.TemporaryDirectory() as tmp:
            candidate = Path(tmp) / "candidate.json"
            args = (
                "--mode", "OfflineOnly", "--portfolio-id", self.portfolio,
                "--attempt", str(self.attempt), "--locks", str(self.locks),
                "--before", str(self.before), "--after", str(self.after),
                "--export", str(self.export), "--replay", str(self.replay),
            )

            def command(action, output=candidate, check=True):
                return run(
                    sys.executable, "scripts/coinbase_accounting_evidence.py",
                    action, *args, "--candidate", str(output), check=check,
                )

            command("build")
            first = candidate.read_bytes()
            self.assertEqual(first, self.candidate())
            command("verify")
            self.assertNotEqual(command("build", check=False).returncode, 0)
            self.assertEqual(first, candidate.read_bytes())
            self.assertNotEqual(command(
                "build", self.state / "claims" / "candidate.json", check=False,
            ).returncode, 0)
            candidate.write_bytes(first + b" ")
            self.assertNotEqual(command("verify", check=False).returncode, 0)

    def test_alternate_observation_keeps_identity_not_bytes(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "after.json"
            body = load(self.after)
            body["start_ms"] += 100
            body["end_ms"] += 100
            save(path, body)
            source = native(
                "accounting_source", "OfflineOnly", self.attempt,
                self.locks, self.before, path,
            ).stdout
            alternative = build(self.scope, self.export_data, self.replay_data, source)
            original = self.candidate()
            self.assertNotEqual(original, alternative)
            self.assertEqual(
                json.loads(original)["body"]["candidate_id"],
                json.loads(alternative)["body"]["candidate_id"],
            )

    def test_native_wrong_mode_refused(self):
        rejected = native(
            "accounting_source", "SupervisedLive", self.attempt,
            self.locks, self.before, self.after, check=False,
        )
        self.assertNotEqual(rejected.returncode, 0)


if __name__ == "__main__":
    unittest.main()
