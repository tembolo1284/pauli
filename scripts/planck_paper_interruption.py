#!/usr/bin/env python3
"""Run interrupted Planck execution and independent recovery."""

import argparse
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile

import planck_paper_journal_audit as journal_audit
import planck_paper_lab as lab


STAGE_TIMEOUT = 60

MAX_RECEIPT_BYTES = 8192


def run_stage(
    binary: Path,
    stage: str,
    endpoint: str,
    run: Path,
    tokens: tuple[int, int],
) -> int:
    if stage not in (
        "interrupt",
        "recover",
        "verify",
    ):
        raise ValueError(
            "unsupported interruption stage"
        )

    with (run / f"{stage}.log").open("xb") as log:
        completed = subprocess.run(
            [
                str(binary),
                stage,
                endpoint,
                str(run / "pauli-state"),
            ],
            input=(
                f"{tokens[0]}\n{tokens[1]}\n"
            ).encode("ascii"),
            stdout=log,
            stderr=subprocess.STDOUT,
            cwd=run,
            env=lab.CHILD_ENV,
            timeout=STAGE_TIMEOUT,
            check=False,
            start_new_session=True,
        )

    return completed.returncode


def read_receipt(
    state: Path,
    name: str,
) -> bytes:
    path = state / name

    if path.is_symlink() or not path.is_file():
        raise ValueError(
            f"missing or invalid receipt: {name}"
        )

    with path.open("rb") as file:
        data = file.read(MAX_RECEIPT_BYTES + 1)

    if not data or len(data) > MAX_RECEIPT_BYTES:
        raise ValueError(
            f"invalid receipt size: {name}"
        )

    return data


def run_interruption_lab(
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
    state = run / "pauli-state"

    result = {
        "mode": "planck-paper-interruption-and-recovery",
        "status": "failed",
        "endpoint": None,
        "interrupt_exit": None,
        "recover_exit": None,
        "verify_exit": None,
        "maker_report_append_only": False,
        "maker_report_bytes_added": None,
        "other_journals_unchanged": False,
        "verification_journals_unchanged": False,
        "receipt_match": False,
        "venue_exit": None,
        "venue_clean_shutdown": False,
    }

    audit = {}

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

                    # Phase 1: deliberately incomplete
                    # execution observation.
                    result["interrupt_exit"] = run_stage(
                        binary,
                        "interrupt",
                        endpoint,
                        run,
                        tokens,
                    )

                    if result["interrupt_exit"] != 0:
                        raise RuntimeError(
                            "interruption stage failed"
                        )

                    original_receipt = read_receipt(
                        state,
                        "interrupted.receipt",
                    )

                    before = journal_audit.snapshot(state)

                    audit["interrupted"] = (
                        journal_audit.fingerprints(before)
                    )

                    if process.poll() is not None:
                        raise RuntimeError(
                            "venue stopped before recovery"
                        )

                    # Phase 2: independently recover the
                    # maker's missing reports.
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

                    after = journal_audit.snapshot(state)

                    audit["recovered"] = (
                        journal_audit.fingerprints(after)
                    )

                    result["maker_report_bytes_added"] = (
                        journal_audit.require_recovery_append(
                            before,
                            after,
                        )
                    )

                    result["maker_report_append_only"] = True
                    result["other_journals_unchanged"] = True

                    recovered_receipt = read_receipt(
                        state,
                        "recovered.receipt",
                    )

                    if (
                        read_receipt(state, "interrupted.receipt")
                        != original_receipt
                    ):
                        raise RuntimeError(
                            "interruption receipt changed"
                        )

                    if process.poll() is not None:
                        raise RuntimeError(
                            "venue stopped before verification"
                        )

                    # Phase 3: verify terminal recovery in
                    # another entirely independent process.
                    result["verify_exit"] = run_stage(
                        binary,
                        "verify",
                        endpoint,
                        run,
                        tokens,
                    )

                    if result["verify_exit"] != 0:
                        raise RuntimeError(
                            "independent verification failed"
                        )

                    verified = journal_audit.snapshot(state)

                    audit["verified"] = (
                        journal_audit.fingerprints(verified)
                    )

                    journal_audit.require_unchanged(
                        after,
                        verified,
                    )

                    result["verification_journals_unchanged"] = True

                    result["receipt_match"] = (
                        read_receipt(state, "interrupted.receipt")
                        == original_receipt
                        and
                        read_receipt(state, "recovered.receipt")
                        == recovered_receipt
                        and
                        read_receipt(state, "verified.receipt")
                        == recovered_receipt
                    )

                    if not result["receipt_match"]:
                        raise RuntimeError(
                            "experiment receipt changed"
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
            result["interrupt_exit"] == 0
            and result["recover_exit"] == 0
            and result["verify_exit"] == 0
            and result["maker_report_append_only"]
            and result["other_journals_unchanged"]
            and result["verification_journals_unchanged"]
            and result["receipt_match"]
            and result["venue_clean_shutdown"]
            and "error" not in result
        ):
            result["status"] = "passed"

        (run / "journal-audit.json").write_text(
            json.dumps(audit, indent=2) + "\n",
            encoding="utf-8",
        )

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
            / "target/debug/examples/planck_paper_interruption"
        ),
    )

    args = parser.parse_args()

    try:
        run, passed = run_interruption_lab(
            args.planckd,
            args.binary,
            lab.REPO / "artifacts/planck-paper-interruption",
        )

    except (OSError, ValueError) as error:
        parser.exit(
            1,
            f"Planck interruption laboratory: {error}\n",
        )

    print(f"Run directory: {run}")
    print(f"Result: {'PASS' if passed else 'FAIL'}")

    return 0 if passed else 1


if __name__ == "__main__":
    raise SystemExit(main())
