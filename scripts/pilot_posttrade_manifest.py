"""Integrity of local diagnostic files, not authenticity or execution state."""

import hashlib
import json
import os
import stat
from pathlib import Path


FILES = (
    "stdout.json",
    "stderr.log",
    "venue-evidence.json",
)

MAX_BYTES = 8 * 1024 * 1024


def digest(path):
    if not stat.S_ISREG(path.lstat().st_mode):
        raise ValueError(
            f"not a regular file: {path.name}"
        )

    h = hashlib.sha256()
    size = 0

    with path.open("rb") as stream:
        for block in iter(
            lambda: stream.read(65536),
            b"",
        ):
            size += len(block)

            if size > MAX_BYTES:
                raise ValueError(
                    f"diagnostic exceeds size limit: {path.name}"
                )

            h.update(block)

    return {
        "sha256": h.hexdigest(),
        "size": size,
    }


def write_new(path, value):
    data = (
        json.dumps(
            value,
            indent=2,
            sort_keys=True,
        ) + "\n"
    ).encode()

    fd = os.open(
        path,
        os.O_WRONLY | os.O_CREAT | os.O_EXCL,
        0o600,
    )

    with os.fdopen(fd, "wb") as stream:
        stream.write(data)
        stream.flush()
        os.fsync(stream.fileno())

    fd = os.open(
        path.parent,
        os.O_RDONLY | os.O_DIRECTORY,
    )

    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def inventory(run):
    actual = {
        p.name
        for p in run.iterdir()
    }

    if not actual <= set(FILES) | {"manifest.json"}:
        raise ValueError(
            "unexpected diagnostic file"
        )

    required = {
        "stdout.json",
        "stderr.log",
    }

    if not required <= actual:
        raise ValueError(
            "missing diagnostic file"
        )

    return {
        name: digest(run / name)
        for name in FILES
        if name in actual
    }


def seal(run, action, exit_code):
    record = {
        "version": 1,
        "action": action,
        "exit_code": exit_code,
        "files": inventory(run),
        "authorizes_trading": False,
    }

    write_new(
        run / "manifest.json",
        record,
    )

    return record


def verify(run):
    run = Path(run)

    manifest = run / "manifest.json"

    digest(manifest)

    record = json.loads(
        manifest.read_text()
    )

    if (
        set(record) != {
            "version",
            "action",
            "exit_code",
            "files",
            "authorizes_trading",
        }
        or record["version"] != 1
        or record["action"] not in {
            "inspect",
            "observe",
            "capture",
            "audit",
            "verify",
        }
        or type(record["exit_code"]) is not int
        or record["authorizes_trading"] is not False
        or record["files"] != inventory(run)
    ):
        raise ValueError(
            "diagnostic manifest does not match retained files"
        )

    return record
