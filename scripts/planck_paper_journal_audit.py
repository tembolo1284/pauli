"""Byte-preservation checks for the fixed Planck paper laboratory."""

import hashlib
from pathlib import Path


JOURNAL_NAMES = (
    "ids.journal",
    "reports.journal",
    "orders.journal",
    "claims.journal",
    "cancels.journal",
)

JOURNAL_PATHS = tuple(
    f"{role}/{name}"
    for role in ("maker", "taker")
    for name in JOURNAL_NAMES
)

MAKER_REPORTS = "maker/reports.journal"

MAX_JOURNAL_BYTES = 8 * 1024 * 1024


def snapshot(state: Path) -> dict[str, bytes]:
    if state.is_symlink() or not state.is_dir():
        raise ValueError(
            "invalid experiment state directory"
        )

    for role in ("maker", "taker"):
        directory = state / role

        if directory.is_symlink() or not directory.is_dir():
            raise ValueError(
                f"invalid client directory: {role}"
            )

    contents = {}

    for relative in JOURNAL_PATHS:
        path = state / relative

        if path.is_symlink() or not path.is_file():
            raise ValueError(
                f"missing or invalid journal: {relative}"
            )

        with path.open("rb") as file:
            data = file.read(MAX_JOURNAL_BYTES + 1)

        if not data or len(data) > MAX_JOURNAL_BYTES:
            raise ValueError(
                f"invalid journal size: {relative}"
            )

        contents[relative] = data

    return contents


def require_complete(
    contents: dict[str, bytes],
) -> None:
    if set(contents) != set(JOURNAL_PATHS):
        raise ValueError(
            "incomplete journal snapshot"
        )


def fingerprints(
    contents: dict[str, bytes],
) -> dict[str, dict]:
    require_complete(contents)

    return {
        relative: {
            "bytes": len(contents[relative]),
            "sha256": hashlib.sha256(
                contents[relative]
            ).hexdigest(),
        }
        for relative in JOURNAL_PATHS
    }


def require_recovery_append(
    before: dict[str, bytes],
    after: dict[str, bytes],
) -> int:
    require_complete(before)
    require_complete(after)

    for relative in JOURNAL_PATHS:
        original = before[relative]
        recovered = after[relative]

        if relative == MAKER_REPORTS:
            if (
                len(recovered) <= len(original)
                or not recovered.startswith(original)
            ):
                raise ValueError(
                    "maker report recovery was not "
                    "an append-only extension"
                )

        elif original != recovered:
            raise ValueError(
                "unexpected journal mutation "
                f"during recovery: {relative}"
            )

    return (
        len(after[MAKER_REPORTS])
        - len(before[MAKER_REPORTS])
    )


def require_unchanged(
    before: dict[str, bytes],
    after: dict[str, bytes],
) -> None:
    require_complete(before)
    require_complete(after)

    for relative in JOURNAL_PATHS:
        if before[relative] != after[relative]:
            raise ValueError(
                "journal changed during independent "
                f"verification: {relative}"
            )
