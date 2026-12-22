"""Offline restart drill for a budgeted BTC-USD order."""

import json
import re
import subprocess
import sys
import tempfile
from pathlib import Path

import pilot_posttrade_paths as paths
from pilot_posttrade_manifest import write_new

ROOT = Path(__file__).resolve().parents[1]
BLOCKED = {"claim", "marker", "decline"}
STATES = {
    "claim": "ClaimOnly",
    "marker": "SendStartedOutcomeMissing",
    "lost-reply": "SendStartedOutcomeMissing",
    "timeout": "UncertainRecorded",
    "decline": "DeclineRecorded",
    "accepted": "AcceptedRecorded",
    "cancel": "AcceptedRecorded",
    "checkpoint": "AcceptedRecorded",
    "complete": "AcceptedRecorded",
}


def require(obj, **fields):
    for key, expected in fields.items():
        value = obj.get(key)
        if type(value) is not type(expected) or value != expected:
            raise ValueError(f"unexpected {key}")


def validate(summary):
    require(summary, version=1, mode="OfflineOnly",
            live_authorization=False, venue_requests=0)
    rows = summary["cases"]
    if [row["case"] for row in rows] != list(STATES):
        raise ValueError("unexpected case sequence")
    for row in rows:
        name = row["case"]
        require(row, state=STATES[name], completed=name not in BLOCKED,
                simulated_submissions=int(name not in {"claim", "marker"}),
                simulated_cancellations=int(name in {"cancel", "checkpoint", "complete"}))
        if not re.fullmatch("[0-9a-f]{64}", row["plan_digest"]):
            raise ValueError("invalid plan digest")
    return rows


def replay(row, first, second):
    if first != second:
        raise ValueError("verification changed across processes")
    report = json.loads(first)
    require(report, version=1, action="verify", mode="OfflineOnly",
            client_order_id="demo-client-1", plan_digest=row["plan_digest"],
            attempt_state=row["state"], approved_budget_cents=2500,
            trading_authorized=False, submission_requests=0, cancellation_requests=0)
    details = report["details"]
    require(details, completion_verified=True, wallet_reconciled=False,
            operator_review_required=False, product_id="BTC-USD",
            venue_order_id="venue-order-1")
    require(details["audit"], terminal_ready=True, venue_status="CANCELLED",
            unique_fills=2, recovered_filled_lots=1_000_000,
            recovered_value="12.37495", recovered_commission="0.003")
    require(details["cash"], approved_budget_cents=2500, status="WithinCap",
            recovered_value_plus_commission="12.37795")
    return report


def cargo(example, *args, stderr=None):
    return subprocess.run(
        ["cargo", "run", "--quiet", "--offline", "--locked", "-p",
         "pauli-submit", "--example", example, "--", *args],
        cwd=ROOT, check=True, stdout=subprocess.PIPE, stderr=stderr,
    ).stdout


def main():
    if sys.argv[1:] != ["--offline"]:
        raise SystemExit("expected --offline")
    artifacts = ROOT / "artifacts"
    artifacts.mkdir(mode=0o700, exist_ok=True)
    output = paths.directory(artifacts) / "coinbase-pilot-drill"
    paths.require_ignored(ROOT, output)
    output.mkdir(mode=0o700, exist_ok=True)
    run = Path(tempfile.mkdtemp(prefix="run-", dir=paths.directory(output)))
    print(f"Drill directory: {run}", flush=True)
    states = run / "states"
    summary = json.loads(cargo("pilot_drill", "--offline", states))
    for row in validate(summary):
        name = row["case"]
        if not row["completed"]:
            print(f"{name}: blocked as expected")
            continue
        state = states / name
        attempt, = (state / "claims").glob("*.attempt.json")
        args = ("pilot_posttrade", "verify", attempt, state / "locks")
        report = replay(row, cargo(*args), cargo(*args))
        write_new(run / f"{name}.json", report)
        print(f"{name}: verified twice, USD 12.37795 within cap")
    write_new(run / "summary.json", summary)
    print("OFFLINE PILOT DRILL PASSED")


if __name__ == "__main__":
    main()
