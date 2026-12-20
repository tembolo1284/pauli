#!/usr/bin/env python3
"""Run a two-client paper execution and independent process recovery."""

import argparse
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile

import planck_paper_lab as lab


STAGE_TIMEOUT = 60


def run_stage(
    binary: Path,
    mode: str,
    endpoint: str,
    run: Path,
    tokens: tuple[int, int],
) -> int:
    if mode not in ("execute", "recover"):
        raise ValueError("unsupported paper experiment stage")

    with (run / f"{mode}.log").open("xb") as log:
        completed = subprocess.run(
            [
                str(binary),
                mode,
                endpoint,
                str(run / "pauli-state"),
            ],
            input=f"{tokens[0]}\n{tokens[1]}\n".encode("ascii"),
            stdout=log,
            stderr=subprocess.STDOUT,
            cwd=run,
            env=lab.CHILD_ENV,
            timeout=STAGE_TIMEOUT,
            check=False,
            start_new_session=True,
        )

    return completed.returncode


def receipts_match(state: Path) -> bool:
    original = state / "executed.receipt"
    recovered = state / "recovered.receipt"

    if not original.is_file() or not recovered.is_file():
        return False

    original_bytes = original.read_bytes()

    return (
        bool(original_bytes)
        and original_bytes == recovered.read_bytes()
    )


def run_execution_lab(
    planckd: Path,
    binary: Path,
    artifact_root: Path,
) -> tuple[Path, bool]:
    planckd = lab.executable(planckd)
    binary = lab.executable(binary)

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
        "mode": "planck-paper-execution-and-recovery",
        "status": "failed",
        "endpoint": None,
        "execute_exit": None,
        "recover_exit": None,
        "receipt_match": False,
        "venue_exit": None,
        "venue_clean_shutdown": False,
    }

    try:
        tokens = lab.fixture_tokens()

        with clients.open("x", encoding="ascii") as file:
            os.fchmod(file.fileno(), 0o600)
            file.write(
                f"7 {tokens[0]}\n8 {tokens[1]}\n"
            )

        (run / "venue-journal").mkdir()

        with socket.socket(
            socket.AF_INET,
            socket.SOCK_DGRAM,
        ) as sink:
            sink.bind(("127.0.0.1", 0))

            with (run / "venue.log").open("xb") as venue_log:
                process = subprocess.Popen(
                    lab.venue_command(
                        planckd,
                        run,
                        sink.getsockname()[1],
                    ),
                    cwd=run,
                    env=lab.CHILD_ENV,
                    stdin=subprocess.DEVNULL,
                    stdout=venue_log,
                    stderr=subprocess.STDOUT,
                    start_new_session=True,
                )

                try:
                    endpoint = lab.wait_ready(
                        process,
                        run / "venue.log",
                    )

                    result["endpoint"] = endpoint

                    result["execute_exit"] = run_stage(
                        binary,
                        "execute",
                        endpoint,
                        run,
                        tokens,
                    )

                    if result["execute_exit"] != 0:
                        raise RuntimeError(
                            "execution failed; no automatic retry"
                        )

                    if process.poll() is not None:
                        raise RuntimeError(
                            "venue stopped before independent recovery"
                        )

                    result["recover_exit"] = run_stage(
                        binary,
                        "recover",
                        endpoint,
                        run,
                        tokens,
                    )

                    if result["recover_exit"] != 0:
                        raise RuntimeError(
                            "recovery failed; no automatic retry"
                        )

                    result["receipt_match"] = receipts_match(
                        run / "pauli-state"
                    )

                    if not result["receipt_match"]:
                        raise RuntimeError(
                            "execution and recovery receipts differ"
                        )

                finally:
                    result["venue_clean_shutdown"] = (
                        lab.stop_venue(process)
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
        clients.unlink(missing_ok=True)

        if (
            result["execute_exit"] == 0
            and result["recover_exit"] == 0
            and result["receipt_match"]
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
        "--binary",
        type=Path,
        default=(
            lab.REPO
            / "target/debug/examples/planck_paper_execution"
        ),
    )

    args = parser.parse_args()

    try:
        run, passed = run_execution_lab(
            args.planckd,
            args.binary,
            lab.REPO / "artifacts/planck-paper-execution",
        )

    except (OSError, ValueError) as error:
        parser.exit(
            1,
            f"Planck execution laboratory: {error}\n",
        )

    print(f"Run directory: {run}")
    print(f"Result: {'PASS' if passed else 'FAIL'}")

    return 0 if passed else 1


if __name__ == "__main__":
    raise SystemExit(main())
