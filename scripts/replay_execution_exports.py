#!/usr/bin/env python3

"""Stage or verify an offline Coinbase execution replay receipt."""

import argparse
import hashlib
import sys

from pauli_execution_export import MODES

from pauli_replay_model import ReplayScope

from pauli_replay_publication import (
    publish_receipt,
    read_receipt,
)

from pauli_replay_receipt import (
    receipt_bytes,
    verify_receipt,
)


def main(argv=None):
    parser = argparse.ArgumentParser(
        description=__doc__
    )

    parser.add_argument(
        "command",
        choices=("build", "verify"),
    )

    parser.add_argument(
        "--mode",
        required=True,
        choices=sorted(MODES),
    )

    parser.add_argument(
        "--portfolio-id",
        required=True,
    )

    parser.add_argument(
        "--product-id",
        required=True,
        choices=("BTC-USD",),
    )

    parser.add_argument(
        "--receipt",
        required=True,
    )

    parser.add_argument(
        "exports",
        nargs="+",
    )

    args = parser.parse_args(argv)

    scope = ReplayScope(
        args.mode,
        args.portfolio_id,
        args.product_id,
    )

    if args.command == "build":
        data = receipt_bytes(
            scope,
            args.exports,
        )

        publish_receipt(
            args.receipt,
            data,
        )

        print("Replay receipt published")

    else:
        data = read_receipt(
            args.receipt
        )

        verify_receipt(
            data,
            scope,
            args.exports,
        )

        print("Replay receipt verified")

    print(
        "receipt_sha256="
        + hashlib.sha256(data).hexdigest()
    )

    print("accounting_posted=false")

    print("trading_authorized=false")

    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())

    except (
        OSError,
        ValueError,
        TypeError,
        KeyError,
        RecursionError,
    ) as exc:

        print(
            f"Replay refused: {exc}",
            file=sys.stderr,
        )

        sys.exit(1)
