"""Time one BTC-USD View-only validation sequence."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

import pilot_posttrade_paths as paths

from pilot_posttrade_manifest import write_new


def validate(report, client_id):
    expected = {
        "version": 1,
        "mode": "view-only-validation-timing",
        "product_id": "BTC-USD",
        "budget_cents": 2500,
        "client_order_id": client_id,
        "live_authorization": False,
        "order_claim_created": False,
        "submission_requests": 0,
        "cancellation_requests": 0,
    }

    if not isinstance(client_id, str) or not client_id:
        raise ValueError("missing client ID")

    for key, value in expected.items():
        if (
            type(report[key]) is not type(value)
            or report[key] != value
        ):
            raise ValueError(f"unexpected {key}")

    rounds = report["venue_rounds_ms"]

    if type(rounds) is not list or len(rounds) != 3:
        raise ValueError("expected three rounds")

    parts = [
        report["setup_ms"],
        *rounds,
        report["final_admission_ms"],
    ]

    total, start, left = (
        report[k]
        for k in (
            "total_ms",
            "initial_window_ms",
            "remaining_ms",
        )
    )

    if any(
        type(n) is not int or n < 0
        for n in [*parts, total, start, left]
    ):
        raise ValueError("invalid timing fields")

    if (
        sum(parts) != total
        or not 0 < left <= start - total
        or start > 30_000
    ):
        raise ValueError("inconsistent timing window")


def run(root):
    env = paths.credentials(root)

    artifacts = paths.directory(
        root / "artifacts"
    )

    for name in ("claims", "locks"):
        paths.require_ignored(
            root,
            paths.directory(
                artifacts / "coinbase-live" / name
            ),
        )

    output = artifacts / "coinbase-pilot-timing"

    paths.require_ignored(root, output)

    output.mkdir(
        mode=0o700,
        exist_ok=True,
    )

    folder = Path(
        tempfile.mkdtemp(
            prefix="run-",
            dir=paths.directory(output),
        )
    )

    print(
        f"Timing directory: {folder}",
        flush=True,
    )

    preview = folder / "preview.json"

    market = [
        "-p",
        "pauli-intent",
        "--example",
        "market_preview",
    ]

    timing = [
        "-p",
        "pauli-submit",
        "--features",
        "live-trading",
        "--example",
        "pilot_timing",
    ]

    def cargo(
        action,
        args,
        *extra,
        capture=False,
    ):
        return subprocess.run(
            [
                "cargo",
                action,
                "--offline",
                "--locked",
                *args,
                *extra,
            ],
            cwd=root,
            check=True,
            text=True,
            stdout=(
                subprocess.PIPE
                if capture
                else None
            ),
        )

    cargo("build", market)

    cargo("build", timing)

    paths.credentials(root)

    cargo(
        "run",
        market,
        "--",
        str(env),
        "BTC-USD",
        "--budget-usd",
        "25.00",
        str(preview),
        capture=True,
    )

    record = json.loads(
        paths.regular(preview).read_text()
    )["record"]

    paths.credentials(root)

    result = cargo(
        "run",
        timing,
        "--",
        "--measure-only",
        str(preview),
        capture=True,
    )

    report = json.loads(
        result.stdout
    )

    validate(
        report,
        record["order_payload"]["client_order_id"],
    )

    write_new(
        folder / "timing.json",
        report,
    )

    print(
        json.dumps(
            report,
            indent=2,
        )
    )


if __name__ == "__main__":
    if sys.argv[1:] != ["--measure-only"]:
        sys.exit("expected --measure-only")

    os.umask(0o077)

    try:
        run(
            Path(__file__).resolve().parents[1]
        )

    except (
        OSError,
        ValueError,
        KeyError,
        TypeError,
        subprocess.CalledProcessError,
    ) as error:
        sys.exit(
            f"Timing failed: {error}"
        )
