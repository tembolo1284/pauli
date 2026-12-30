#!/usr/bin/env python3
"""Launch an isolated Planck process and a login-only Pauli wire probe."""

import argparse
import json
import os
from pathlib import Path
import re
import secrets
import socket
import subprocess
import tempfile
import time


REPO = Path(__file__).resolve().parents[1]

BANNER = re.compile(
    r"order entry on 127\.0\.0\.1:([0-9]{1,5})"
)

CHILD_ENV = {
    "PATH": os.defpath,
    "LANG": "C",
    "LC_ALL": "C",
}


def executable(path: Path) -> Path:
    path = path.expanduser().resolve(strict=True)

    if not path.is_file() or not os.access(path, os.X_OK):
        raise ValueError(f"not an executable: {path}")

    return path


def fixture_tokens() -> tuple[int, int]:
    first = secrets.randbelow((1 << 64) - 1) + 1
    second = first

    while second == first:
        second = secrets.randbelow((1 << 64) - 1) + 1

    return first, second


def venue_command(
    binary: Path,
    run: Path,
    feed_port: int,
) -> list[str]:
    return [
        str(binary),
        "--listen", "127.0.0.1:0",
        "--feed", f"127.0.0.1:{feed_port}",
        "--retransmit", "127.0.0.1:0",
        "--shards", "1",
        "--symbols", "1",
        "--band-low", "0",
        "--band-ticks", "16384",
        "--orders", "1024",
        "--clients", str(run / "clients.txt"),
        "--journal", str(run / "venue-journal"),
        "--durable",
        "--identity", "create",
        "--on-journal-failure", "stop",
        "--retain-reports", "1024",
        "--retain-sessions", "8",
        "--heartbeat", "0",
        "--idle-timeout", "0",
        "--huge", "off",
        "--idle", "sleep",
    ]


def ready_endpoint(banner: str) -> str | None:
    lines = banner.splitlines()

    if "ready" not in lines:
        return None

    entries = [
        line
        for line in lines
        if line.startswith("order entry on ")
    ]

    if len(entries) != 1:
        raise ValueError("missing or repeated order-entry banner")

    match = BANNER.fullmatch(entries[0])

    if match is None or not 1 <= int(match[1]) <= 65535:
        raise ValueError(
            "venue did not advertise a concrete loopback endpoint"
        )

    return f"127.0.0.1:{int(match[1])}"


def wait_ready(
    process: subprocess.Popen,
    log: Path,
    timeout: float = 20.0,
) -> str:
    deadline = time.monotonic() + timeout

    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError("venue exited before readiness")

        # planckd line-buffers its banner; the same owned
        # process writes this log.
        endpoint = ready_endpoint(
            log.read_text(
                encoding="utf-8",
                errors="replace",
            )
        )

        if endpoint is not None:
            return endpoint

        time.sleep(0.05)

    raise TimeoutError("venue readiness timed out")


def stop_venue(process: subprocess.Popen) -> bool:
    if process.poll() is not None:
        return False

    process.terminate()

    try:
        return process.wait(timeout=10) == 0

    except subprocess.TimeoutExpired:
        process.kill()
        process.wait(timeout=5)

        return False


def run_lab(
    planckd: Path,
    probe: Path,
    artifact_root: Path,
) -> tuple[Path, bool]:
    planckd = executable(planckd)
    probe = executable(probe)

    artifact_root.mkdir(
        parents=True,
        exist_ok=True,
    )

    run = Path(
        tempfile.mkdtemp(
            prefix="run-",
            dir=artifact_root.resolve(),
        )
    )

    clients = run / "clients.txt"

    result = {
        "mode": "planck-paper-login-only",
        "status": "failed",
        "endpoint": None,
        "probe_exit": None,
        "venue_exit": None,
        "venue_clean_shutdown": False,
    }

    process = None
    probe_ok = False

    try:
        first, second = fixture_tokens()

        with clients.open("x", encoding="ascii") as file:
            os.fchmod(file.fileno(), 0o600)
            file.write(f"7 {first}\n8 {second}\n")

        (run / "venue-journal").mkdir()

        # Reserve a local UDP destination for the lifetime
        # of the experiment.
        with socket.socket(
            socket.AF_INET,
            socket.SOCK_DGRAM,
        ) as sink:
            sink.bind(("127.0.0.1", 0))

            with (run / "venue.log").open("xb") as venue_log:
                process = subprocess.Popen(
                    venue_command(
                        planckd,
                        run,
                        sink.getsockname()[1],
                    ),
                    cwd=run,
                    env=CHILD_ENV,
                    stdin=subprocess.DEVNULL,
                    stdout=venue_log,
                    stderr=subprocess.STDOUT,
                    start_new_session=True,
                )

                try:
                    endpoint = wait_ready(
                        process,
                        run / "venue.log",
                    )

                    result["endpoint"] = endpoint

                    with (run / "probe.log").open("xb") as probe_log:
                        completed = subprocess.run(
                            [str(probe), endpoint],
                            input=f"{first}\n{second}\n".encode(
                                "ascii"
                            ),
                            stdout=probe_log,
                            stderr=subprocess.STDOUT,
                            cwd=run,
                            env=CHILD_ENV,
                            timeout=35,
                            check=False,
                            start_new_session=True,
                        )

                    result["probe_exit"] = completed.returncode
                    probe_ok = completed.returncode == 0

                    if not probe_ok:
                        result["error"] = "login probe failed"

                finally:
                    result["venue_clean_shutdown"] = stop_venue(
                        process
                    )
                    result["venue_exit"] = process.returncode

    except (
        OSError,
        ValueError,
        RuntimeError,
        subprocess.SubprocessError,
    ) as error:
        result["error"] = str(error)

    except KeyboardInterrupt:
        result["error"] = "interrupted"

    finally:
        # These were disposable local credentials, not
        # Coinbase credentials.
        clients.unlink(missing_ok=True)

        if (
            probe_ok
            and result["venue_clean_shutdown"]
            and "error" not in result
        ):
            result["status"] = "passed"

        (run / "result.json").write_text(
            json.dumps(result, indent=2) + "\n",
            encoding="utf-8",
        )

    return run, result["status"] == "passed"


def main() -> int:
    parser = argparse.ArgumentParser(
        description=__doc__
    )

    parser.add_argument(
        "--planckd",
        type=Path,
        required=True,
    )

    parser.add_argument(
        "--probe",
        type=Path,
        default=(
            REPO
            / "target/debug/examples/planck_paper_probe"
        ),
    )

    args = parser.parse_args()

    try:
        run, passed = run_lab(
            args.planckd,
            args.probe,
            REPO / "artifacts/planck-paper-lab",
        )

    except (OSError, ValueError) as error:
        parser.exit(
            1,
            f"planck paper lab: {error}\n",
        )

    print(f"Run directory: {run}")
    print(f"Result: {'PASS' if passed else 'FAIL'}")

    return 0 if passed else 1


if __name__ == "__main__":
    raise SystemExit(main())
