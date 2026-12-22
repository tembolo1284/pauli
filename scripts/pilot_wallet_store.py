"""Checksummed local diagnostics. No execution authority."""
import hashlib
import json

from pilot_posttrade_manifest import write_new
from pilot_posttrade_paths import regular


def checksum(body):
    raw = json.dumps(body, sort_keys=True, ensure_ascii=False, separators=(",", ":"))
    return hashlib.sha256(raw.encode()).hexdigest()


def save(path, body):
    write_new(path, {"version": 1, "body": body, "sha256": checksum(body)})


def load(path):
    with regular(path).open("rb") as stream:
        data = stream.read(1_048_577)
    if len(data) > 1_048_576:
        raise ValueError("oversized wallet evidence")
    record = json.loads(data)
    body = record["body"]
    if record["version"] != 1 or checksum(body) != record["sha256"]:
        raise ValueError("wallet evidence changed")
    return body


def publish(folder, result, before, after, verify):
    record = dict(result, before_sha256=checksum(before), after_sha256=checksum(after))
    path = folder / "wallet.json"
    if verify:
        if checksum(load(path)) != checksum(record):
            raise ValueError("wallet replay differs from saved report")
    else:
        save(path, record)
    return 0 if record["wallet"]["status"] == "matched" else 3
