"""Report only known fields from one saved BTC-USD practice or pilot preview."""
import json
import re
import sys
from pathlib import Path

import pilot_posttrade_paths as paths
import pilot_wallet_paths as dirs
from pilot_wallet_store import checksum

POST_ONLY = "PREVIEW_INVALID_LIMIT_PRICE_POST_ONLY"


def summary(path):
    with paths.regular(path).open("rb") as stream:
        raw = stream.read(1_048_577)
    if len(raw) > 1_048_576:
        raise ValueError("oversized preview")
    data = json.loads(raw)
    record = data["record"]
    if data["version"] != 1 or checksum(record) != data["sha256"]:
        raise ValueError("invalid preview envelope")
    if record["order_payload"]["product_id"] != "BTC-USD":
        raise ValueError("unexpected product")
    p = record["preview"]
    errors, warnings = p["errs"], p["warning"]
    for codes in (errors, warnings):
        if not isinstance(codes, list) or not all(isinstance(x, str) for x in codes):
            raise ValueError("invalid preview codes")
    passed = record["local_preflight_passed"]
    if type(passed) is not bool:
        raise ValueError("missing combined decision")
    has_id = bool((p.get("preview_id") or "").strip())
    if POST_ONLY in errors:
        reason = POST_ONLY
    elif errors or warnings or not has_id:
        reason = "venue preview not clean"
    elif not passed:
        reason = "local, market or cost check failed"
    else:
        reason = "saved checks passed"
    return (f"Historical preview only | {reason} | errors={len(errors)} "
            f"warnings={len(warnings)} id_present={has_id} combined_pass={passed}")


def describe(path):
    try:
        return summary(path)
    except (OSError, ValueError, KeyError, TypeError, AttributeError, RecursionError):
        return "Preview evidence unavailable or invalid. Preserve the original run."


def main(args):
    if len(args) != 1 or not re.fullmatch(r"run-[A-Za-z0-9_-]+", args[0]):
        raise ValueError("expected one wallet run name")
    root = Path(__file__).resolve().parents[1]
    run, _ = dirs.existing(root, dirs.location(root) / args[0], False)
    print(summary(run / "preview.json"))


if __name__ == "__main__":
    try:
        main(sys.argv[1:])
    except (OSError, ValueError, KeyError, TypeError, AttributeError, RecursionError):
        sys.exit("Cannot read verified preview. Check the exact wallet run name and evidence.")
