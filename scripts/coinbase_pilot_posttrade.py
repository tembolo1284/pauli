#!/usr/bin/env python3
"""One explicit diagnostic operation against a saved live attempt."""

import argparse
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

import pilot_posttrade_manifest as manifests
import pilot_posttrade_paths as paths


def main(argv=None):
    parser = argparse.ArgumentParser(
        description=__doc__
    )

    parser.add_argument(
        "action",
        choices=[
            "inspect",
            "observe",
            "capture",
            "audit",
            "verify",
        ],
    )

    parser.add_argument(
        "attempt"
    )

    parser.add_argument(
        "--evidence"
    )

    options = parser.parse_args(argv)

    if (
        options.action == "audit"
    ) != (
        options.evidence is not None
    ):
        parser.error(
            "only audit requires --evidence"
        )

    root = Path.cwd().resolve()

    if not (
        root / "crates/pauli-submit/Cargo.toml"
    ).is_file():
        raise ValueError(
            "run from Pauli repository root"
        )

    attempt, locks = paths.live_target(
        root,
        options.attempt,
    )

    env = (
        paths.credentials(root)
        if options.action in {
            "observe",
            "capture",
        }
        else None
    )

    evidence = (
        paths.regular(
            Path(options.evidence)
        )
        if options.evidence
        else None
    )

    if evidence:
        paths.require_ignored(
            root,
            evidence,
        )

    run = Path(
        tempfile.mkdtemp(
            prefix="run-",
            dir=paths.report_root(root),
        )
    )

    print(
        f"Diagnostic directory: {run}",
        flush=True,
    )

    command = [
        "cargo",
        "run",
        "--offline",
        "--locked",
        "-p",
        "pauli-submit",
    ]

    if env is not None:
        command += [
            "--features",
            "live-trading",
        ]

    command += [
        "--example",
        "pilot_posttrade",
        "--",
        options.action,
        str(attempt),
        str(locks),
    ]

    if env is not None:
        command.append(
            str(env)
        )

    if options.action == "capture":
        command.append(
            str(run / "venue-evidence.json")
        )

    if evidence is not None:
        command.append(
            str(evidence)
        )

    with (
        (run / "stdout.json").open("xb") as stdout,
        (run / "stderr.log").open("xb") as stderr,
    ):
        result = subprocess.run(
            command,
            cwd=root,
            stdout=stdout,
            stderr=stderr,
            check=False,
        )

        for stream in (stdout, stderr):
            stream.flush()
            os.fsync(stream.fileno())

    code = result.returncode

    if code in (0, 3):
        try:
            report = json.loads(
                (run / "stdout.json").read_text()
            )

            if (
                report["version"] != 1
                or report["action"] != options.action
                or report["mode"] != "SupervisedLive"
                or report["submission_requests"] != 0
                or report["cancellation_requests"] != 0
                or report["trading_authorized"] is not False
            ):
                raise ValueError(
                    "unexpected diagnostic report"
                )

            if (
                options.action == "capture"
                and code == 0
            ):
                paths.regular(
                    run / "venue-evidence.json"
                )

        except (
            KeyError,
            OSError,
            TypeError,
            ValueError,
        ):
            code = 1

    manifests.seal(
        run,
        options.action,
        code,
    )

    if code in (0, 3):
        print(
            (run / "stdout.json").read_text(),
            end="",
        )

    if code:
        print(
            "Diagnostic did not establish success; "
            "retain files, do not resend.",
            file=sys.stderr,
        )

    return code if code >= 0 else 1


if __name__ == "__main__":
    try:
        sys.exit(main())

    except (OSError, ValueError) as error:
        print(
            f"Pilot diagnostic refused: {error}",
            file=sys.stderr,
        )

        sys.exit(1)
