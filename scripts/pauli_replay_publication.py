"""Bounded reads and no-replace publication for private replay receipts."""

import os
import stat
import tempfile

from pathlib import Path

from pauli_execution_export import check

from pauli_replay_receipt import MAX_RECEIPT_BYTES


def read_receipt(path):
    fd = os.open(
        path,
        os.O_RDONLY
        | os.O_NOFOLLOW
        | os.O_NONBLOCK,
    )

    with os.fdopen(fd, "rb") as handle:
        check(
            stat.S_ISREG(
                os.fstat(handle.fileno()).st_mode
            ),
            "regular receipt file required",
        )

        data = handle.read(
            MAX_RECEIPT_BYTES + 1
        )

    check(
        len(data) <= MAX_RECEIPT_BYTES,
        "receipt too large",
    )

    return data


def publish_receipt(path, data):
    """Create a private complete file without replacing a destination."""

    check(
        len(data) <= MAX_RECEIPT_BYTES,
        "receipt too large",
    )

    path = Path(path)

    parent = path.parent

    fd, temp = tempfile.mkstemp(
        prefix=".pauli-replay-",
        dir=parent,
    )

    try:
        with os.fdopen(fd, "wb") as handle:
            handle.write(data)
            handle.flush()

            os.fsync(
                handle.fileno()
            )

        # Hard-link publication is atomic and fails
        # if the destination already exists.

        os.link(temp, path)

    finally:
        os.unlink(temp)

    # If synchronization fails, publication may
    # already exist. Do not delete or retry.

    directory = os.open(
        parent,
        os.O_RDONLY | os.O_DIRECTORY,
    )

    try:
        os.fsync(directory)

    finally:
        os.close(directory)
