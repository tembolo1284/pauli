#!/usr/bin/env python3
"""Verify and summarize exported Pauli execution evidence; no posting."""

import argparse
import json
import sys

from pauli_execution_export import load

from pauli_execution_export_index import summarize


def main(argv=None):
    parser = argparse.ArgumentParser(
        description=__doc__
    )

    parser.add_argument(
        "--mode",
        required=True,

        choices=[
            "OfflineOnly",
            "SupervisedLive",
        ],
    )

    parser.add_argument(
        "exports",
        nargs="+",
    )

    options = parser.parse_args(argv)

    result = summarize(
        (
            load(
                path,
                options.mode,
            )

            for path in options.exports
        ),
        options.mode,
    )

    print(
        json.dumps(
            result,
            indent=2,
            sort_keys=True,
        )
    )

    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())

    except (
        OSError,
        ValueError,
        TypeError,
        KeyError,
    ) as error:
        print(
            f"Execution export refused: {error}",
            file=sys.stderr,
        )

        sys.exit(1)
