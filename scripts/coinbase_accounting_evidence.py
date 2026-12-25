#!/usr/bin/env python3
"""Build or reconstruct one private accounting candidate, without venue access."""

import argparse
import os
import stat
import subprocess
import sys
from pathlib import Path

from pauli_accounting_candidate import build, sha
from pauli_execution_export import check
from pauli_replay_model import ReplayScope
from pauli_replay_publication import publish_receipt, read_receipt
import pilot_posttrade_paths as paths

ROOT = Path(__file__).resolve().parents[1]


def destination(args):
    output = Path(args.candidate)
    parent = paths.directory(output.parent.absolute())
    check(not stat.S_IMODE(parent.stat().st_mode) & 0o077, "private output directory required")
    protected = [
        Path(args.attempt).resolve(strict=True).parent,
        Path(args.locks).resolve(strict=True),
        Path(args.before).resolve(strict=True).parent,
        Path(args.after).resolve(strict=True).parent,
        ROOT / "artifacts/coinbase-live",
        ROOT / "artifacts/coinbase-pilot-wallet",
    ]
    check(
        not any(parent == p or p in parent.parents for p in protected),
        "candidate destination overlaps source state",
    )
    if args.mode == "SupervisedLive":
        base = ROOT / "artifacts/coinbase-accounting-evidence"
        check(parent == base or base in parent.parents, "select ignored accounting evidence directory")
        paths.require_ignored(ROOT, parent)
    return parent / output.name


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("build", "verify"))
    parser.add_argument("--mode", choices=("OfflineOnly", "SupervisedLive"), required=True)
    parser.add_argument("--portfolio-id", required=True)
    for key in ("attempt", "locks", "before", "after", "export", "replay", "candidate"):
        parser.add_argument(f"--{key}", required=True)
    args = parser.parse_args(argv)
    check(Path.cwd() == ROOT, "run from the original repository root")
    scope = ReplayScope(args.mode, args.portfolio_id, "BTC-USD")
    output = destination(args)
    export_data = read_receipt(args.export)
    replay_data = read_receipt(args.replay)
    source = subprocess.run(
        [
            "cargo", "run", "--quiet", "--offline", "--locked",
            "-p", "pauli-submit", "--example", "accounting_source", "--",
            args.mode, args.attempt, args.locks, args.before, args.after,
        ],
        cwd=ROOT, check=True, stdout=subprocess.PIPE,
    ).stdout
    result = build(scope, export_data, replay_data, source)
    check(
        read_receipt(args.export) == export_data and read_receipt(args.replay) == replay_data,
        "replay input changed",
    )
    if args.action == "build":
        publish_receipt(output, result)
    else:
        check(read_receipt(output) == result, "candidate differs from reconstructed evidence")
    print(f"Accounting candidate {args.action} passed")
    print(f"candidate_sha256={sha(result)}")
    print("posting_authorized=false")
    print("trading_authorized=false")
    return 0


if __name__ == "__main__":
    os.umask(0o077)
    try:
        sys.exit(main())
    except (ValueError, KeyError, TypeError, OSError, RecursionError, subprocess.CalledProcessError) as exc:
        sys.exit(f"Accounting evidence refused: {exc}")
