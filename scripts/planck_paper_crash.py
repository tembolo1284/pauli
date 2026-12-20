#!/usr/bin/env python3
"""Kill a paper execution process after independent market-data evidence."""

import argparse
import json
import os
from pathlib import Path
import signal
import socket
import struct
import subprocess
import tempfile
import time

import planck_paper_interruption as interruption
import planck_paper_journal_audit as journal_audit
import planck_paper_lab as lab


HEADER = struct.Struct("<QHHI")
ADD = struct.Struct("<HBBHBBQiIQ")

PREFIX = (
    b"mode=planck-paper-crash-recovery\n"
    b"maker_durable_reports=0\n"
    b"control_durable_reports=0\n"
    b"submission_requests=1\n"
    b"cancellation_requests=0\n"
)


def resting_order_id(packet: bytes) -> int | None:
    """Accept only a first, single-order event on the empty lab feed."""

    if len(packet) < HEADER.size:
        raise ValueError("truncated market-data header")

    sequence, count, stream, reserved = HEADER.unpack_from(packet)

    if sequence != 1 or stream != 0 or reserved != 0:
        raise ValueError("unexpected market-data stream or sequence")

    if count == 0 and len(packet) == HEADER.size:
        return None

    if count != 1 or len(packet) != HEADER.size + ADD.size:
        raise ValueError("expected one resting-order event")

    (
        length,
        kind,
        reserved1,
        symbol,
        side,
        reserved2,
        order_id,
        price,
        quantity,
        timestamp,
    ) = ADD.unpack_from(packet, HEADER.size)

    if (
        length != ADD.size
        or kind != 0x40
        or reserved1 != 0
        or reserved2 != 0
        or symbol != 1
        or side != 0
        or price != 10004
        or quantity != 10
        or order_id == 0
        or timestamp == 0
    ):
        raise ValueError("market-data event does not match the fixture")

    return order_id


def wait_boundary(
    process: subprocess.Popen,
    state: Path,
    sink: socket.socket,
    timeout: float = 30.0,
) -> int:
    deadline = time.monotonic() + timeout
    order_id = None

    sink.settimeout(0.1)

    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(
                "paper process exited before crash boundary"
            )

        marker = state / "ready-to-kill"

        if marker.exists():
            if interruption.read_receipt(
                state, "ready-to-kill"
            ) != b"ready-to-kill\n":
                raise ValueError("invalid crash boundary marker")

            if interruption.read_receipt(
                state, "crash-prefix.receipt"
            ) != PREFIX:
                raise ValueError("invalid crash prefix")

            if order_id is not None:
                return order_id

        try:
            packet, source = sink.recvfrom(1401)
        except socket.timeout:
            continue

        if source[0] != "127.0.0.1":
            raise ValueError("non-loopback market-data source")

        observed = resting_order_id(packet)

        if observed is not None:
            if order_id is not None:
                raise ValueError(
                    "unexpected second resting-order event"
                )

            order_id = observed

    raise TimeoutError(
        "crash boundary or market-data evidence timed out"
    )


def park_and_kill(
    binary: Path,
    endpoint: str,
    run: Path,
    tokens: tuple[int, int],
    sink: socket.socket,
) -> tuple[int, int]:
    state = run / "pauli-state"

    with (run / "park.log").open("xb") as log:
        process = subprocess.Popen(
            [str(binary), "park", endpoint, str(state)],
            cwd=run,
            env=lab.CHILD_ENV,
            stdin=subprocess.PIPE,
            stdout=log,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )

        try:
            if process.stdin is None:
                raise RuntimeError(
                    "missing fictional credential pipe"
                )

            with process.stdin as pipe:
                pipe.write(
                    f"{tokens[0]}\n{tokens[1]}\n".encode("ascii")
                )

            order_id = wait_boundary(process, state, sink)

            with (state / "venue-order-id").open(
                "x", encoding="ascii"
            ) as evidence:
                evidence.write(f"{order_id}\n")
                evidence.flush()
                os.fsync(evidence.fileno())

            process.kill()
            exit_code = process.wait(timeout=10)

            if exit_code != -signal.SIGKILL:
                raise RuntimeError(
                    "process did not terminate by SIGKILL"
                )

            return exit_code, order_id

        finally:
            if process.poll() is None:
                process.kill()
                process.wait(timeout=10)


def run_crash_lab(
    planckd: Path,
    binary: Path,
    artifact_root: Path,
) -> tuple[Path, bool]:
    planckd = lab.executable(planckd)
    binary = lab.executable(binary)

    artifact_root.mkdir(parents=True, exist_ok=True)

    run = Path(tempfile.mkdtemp(
        prefix="run-",
        dir=artifact_root.resolve(),
    ))

    clients = run / "clients.txt"
    state = run / "pauli-state"

    result = {
        "mode": "planck-paper-crash-and-recovery",
        "status": "failed",
        "endpoint": None,
        "park_exit": None,
        "market_data_order_id": None,
        "recover_exit": None,
        "verify_exit": None,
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
            file.write(f"7 {tokens[0]}\n8 {tokens[1]}\n")

        (run / "venue-journal").mkdir()

        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sink:
            sink.bind(("127.0.0.1", 0))

            with (run / "venue.log").open("xb") as venue_log:
                venue = subprocess.Popen(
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
                        venue, run / "venue.log"
                    )

                    result["endpoint"] = endpoint

                    exit_code, order_id = park_and_kill(
                        binary,
                        endpoint,
                        run,
                        tokens,
                        sink,
                    )

                    result["park_exit"] = exit_code
                    result["market_data_order_id"] = order_id

                    before = journal_audit.snapshot(state)

                    audit["crashed"] = (
                        journal_audit.fingerprints(before)
                    )

                    identity = interruption.read_receipt(
                        state, "venue-order-id"
                    )

                    if venue.poll() is not None:
                        raise RuntimeError(
                            "venue stopped before recovery"
                        )

                    result["recover_exit"] = (
                        interruption.run_stage(
                            binary,
                            "recover",
                            endpoint,
                            run,
                            tokens,
                        )
                    )

                    if result["recover_exit"] != 0:
                        raise RuntimeError("crash recovery failed")

                    after = journal_audit.snapshot(state)

                    audit["recovered"] = (
                        journal_audit.fingerprints(after)
                    )

                    result["maker_report_bytes_added"] = (
                        journal_audit.require_recovery_append(
                            before, after
                        )
                    )

                    result["other_journals_unchanged"] = True

                    receipt = interruption.read_receipt(
                        state, "recovered.receipt"
                    )

                    if venue.poll() is not None:
                        raise RuntimeError(
                            "venue stopped before verification"
                        )

                    result["verify_exit"] = (
                        interruption.run_stage(
                            binary,
                            "verify",
                            endpoint,
                            run,
                            tokens,
                        )
                    )

                    if result["verify_exit"] != 0:
                        raise RuntimeError(
                            "crash verification failed"
                        )

                    verified = journal_audit.snapshot(state)

                    audit["verified"] = (
                        journal_audit.fingerprints(verified)
                    )

                    journal_audit.require_unchanged(
                        after, verified
                    )

                    result[
                        "verification_journals_unchanged"
                    ] = True

                    result["receipt_match"] = (
                        interruption.read_receipt(
                            state, "verified.receipt"
                        ) == receipt
                        and interruption.read_receipt(
                            state, "recovered.receipt"
                        ) == receipt
                        and interruption.read_receipt(
                            state, "crash-prefix.receipt"
                        ) == PREFIX
                        and interruption.read_receipt(
                            state, "venue-order-id"
                        ) == identity
                    )

                    if not result["receipt_match"]:
                        raise RuntimeError(
                            "crash receipt changed"
                        )

                finally:
                    result["venue_clean_shutdown"] = (
                        lab.stop_venue(venue)
                    )

                    result["venue_exit"] = venue.returncode

    except (
        OSError,
        RuntimeError,
        ValueError,
        subprocess.SubprocessError,
    ) as error:
        result["error"] = str(error)

    except KeyboardInterrupt:
        result["error"] = "interrupted"

    finally:
        clients.unlink(missing_ok=True)

        if (
            result["park_exit"] == -signal.SIGKILL
            and result["market_data_order_id"] is not None
            and result["recover_exit"] == 0
            and result["verify_exit"] == 0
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
    parser = argparse.ArgumentParser(description=__doc__)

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
            / "target/debug/examples/planck_paper_crash"
        ),
    )

    args = parser.parse_args()

    try:
        run, passed = run_crash_lab(
            args.planckd,
            args.binary,
            lab.REPO / "artifacts/planck-paper-crash",
        )

    except (OSError, ValueError) as error:
        parser.exit(
            1,
            f"Planck crash laboratory: {error}\n",
        )

    print(f"Run directory: {run}")
    print(f"Result: {'PASS' if passed else 'FAIL'}")

    return 0 if passed else 1


if __name__ == "__main__":
    raise SystemExit(main())
