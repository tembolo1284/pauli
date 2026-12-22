"""Local path checks for the first Coinbase pilot; no API access."""

import re
import stat
import subprocess
from pathlib import Path


ATTEMPT_NAME = re.compile(
    r"[0-9a-f]{64}\.attempt\.json\Z"
)


def git(root, *args):
    return subprocess.run(
        ["git", *args],
        cwd=root,
        capture_output=True,
        check=False,
    )


def require_ignored(root, path):
    relative = path.relative_to(root).as_posix()

    tracked = git(
        root,
        "ls-files",
        "--",
        relative,
    )

    if tracked.returncode != 0 or tracked.stdout:
        raise ValueError(
            f"path must not be tracked: {relative}"
        )

    ignored = git(
        root,
        "check-ignore",
        "-q",
        "--",
        relative,
    )

    if ignored.returncode != 0:
        raise ValueError(
            f"path must be ignored: {relative}"
        )


def regular(path):
    if not stat.S_ISREG(path.lstat().st_mode):
        raise ValueError(
            f"regular file required: {path}"
        )

    return path.resolve(strict=True)


def directory(path):
    if not stat.S_ISDIR(path.lstat().st_mode):
        raise ValueError(
            f"existing directory required: {path}"
        )

    resolved = path.resolve(strict=True)

    if resolved != path.absolute():
        raise ValueError(
            f"directory cannot traverse symlinks: {path}"
        )

    return resolved


def live_target(root, attempt):
    claims = directory(
        root / "artifacts/coinbase-live/claims"
    )

    locks = directory(
        root / "artifacts/coinbase-live/locks"
    )

    if (
        claims == locks
        or claims in locks.parents
        or locks in claims.parents
    ):
        raise ValueError(
            "claim and lock directories must be independent"
        )

    require_ignored(root, claims)
    require_ignored(root, locks)

    path = regular(Path(attempt))

    if (
        path.parent != claims
        or not ATTEMPT_NAME.fullmatch(path.name)
    ):
        raise ValueError(
            "select one original canonical live attempt file"
        )

    return path, locks


def credentials(root):
    path = root / ".env_dev"

    regular(path)

    require_ignored(root, path)

    if stat.S_IMODE(path.stat().st_mode) not in (
        0o400,
        0o600,
    ):
        raise ValueError(
            ".env_dev permissions must be 400 or 600"
        )

    return path


def report_root(root):
    artifacts = directory(
        root / "artifacts"
    )

    destination = (
        artifacts / "coinbase-pilot-posttrade"
    )

    require_ignored(
        root,
        destination,
    )

    destination.mkdir(
        mode=0o700,
        exist_ok=True,
    )

    return directory(destination)
