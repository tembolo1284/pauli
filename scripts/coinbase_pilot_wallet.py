"""BTC-USD wallet baseline, post-completion observation and local replay."""
import json
import os
import subprocess
import sys
from pathlib import Path

import pilot_posttrade_paths as paths
import pilot_preview_diagnostic as diagnostic
import pilot_wallet_paths as dirs
import pilot_wallet_store as store

ROOT = Path(__file__).resolve().parents[1]
WALLET = ["-p", "pauli-submit", "--example", "pilot_wallet"]
MARKET = ["-p", "pauli-intent", "--example", "market_preview"]


def cargo(action, target, *args):
    return subprocess.run(
        ["cargo", action, "--quiet", "--offline", "--locked", *target, *args],
        cwd=ROOT, check=True, stdout=subprocess.PIPE,
    ).stdout


def invoke(*args):
    return json.loads(cargo("run", WALLET, "--", *args))


def start(*, practice_offset_bps=None):
    extra = []
    if practice_offset_bps is not None:
        if type(practice_offset_bps) is not int or not 5 <= practice_offset_bps <= 50:
            raise ValueError("practice offset must be 5 to 50 whole basis points")
        extra = ["--offset-bps", str(practice_offset_bps)]
    paths.credentials(ROOT)
    for sub in ("claims", "locks"):
        paths.require_ignored(ROOT, paths.directory(ROOT / "artifacts/coinbase-live" / sub))
    cargo("build", WALLET)
    cargo("build", MARKET)
    run = dirs.new_run(ROOT)
    print(f"Wallet run: {run}", flush=True)
    preview = run / "preview.json"
    if extra:
        print(f"Practice only. Initial offset {practice_offset_bps} bps below bid.", flush=True)
    try:
        cargo("run", MARKET, "--", paths.credentials(ROOT), "BTC-USD",
              "--budget-usd", "25.00", preview, *extra)
    except subprocess.CalledProcessError:
        print(diagnostic.describe(preview), file=sys.stderr)
        raise
    paths.credentials(ROOT)
    before = invoke("before", paths.regular(preview))
    store.save(run / "before.json", before)
    print("View-only baseline saved. No approval, claim or order.")
    for key in ("usd", "btc"):
        b = before[key]
        print(f"{key.upper()} available={b['available']} held={b['held']}")
    return run


def baseline():
    start()
    return 0


def main(args):
    if args == ["baseline"]:
        return baseline()
    if len(args) != 3 or args[0] not in ("after", "audit", "verify"):
        raise ValueError("expected baseline, after RUN ATTEMPT or audit/verify OBSERVATION ATTEMPT")
    op, name, target = args
    run, folder = dirs.existing(ROOT, name, op != "after")
    attempt, _ = paths.live_target(ROOT, target)
    first = run / "before.json"
    before = store.load(first)
    if op == "after":
        paths.credentials(ROOT)
        folder = dirs.fresh(run, "observation-")
        print(f"Observation: {folder}", flush=True)
        store.save(folder / "after.json", invoke("after", attempt, first))
    last = folder / "after.json"
    after = store.load(last)
    result = invoke("verify", attempt, first, last)
    if store.load(first) != before or store.load(last) != after:
        raise ValueError("observations changed during verification")
    code = store.publish(folder, result, before, after, op == "verify")
    print(json.dumps(result["wallet"], indent=2))
    return code


if __name__ == "__main__":
    os.umask(0o077)
    try:
        sys.exit(main(sys.argv[1:]))
    except (ValueError, TypeError, KeyError, OSError, subprocess.CalledProcessError) as error:
        sys.exit(f"Wallet check failed: {error}")
