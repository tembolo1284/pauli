#!/usr/bin/env bash

# Fictional accepted order and terminal recovery.
# No credentials or network.

set -euo pipefail

umask 077

cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

[[ -f crates/pauli-submit/Cargo.toml ]] || exit 1

root="artifacts/coinbase-pilot-posttrade-demo"

git check-ignore -q -- "$root/" || {
    echo "Demo directory must be ignored" >&2
    exit 1
}

[[ -z "$(git ls-files -- "$root")" ]] || exit 1

[[ ! -L artifacts && ! -L "$root" ]] || exit 1

mkdir -p -- "$root"

run="$(mktemp -d "$root/run-XXXXXXXX")"

echo "Offline demo directory: $run"

cargo run --offline --locked \
    -p pauli-submit \
    --example complete_order -- \
    demo "$run/state" \
    > "$run/demo.log"

shopt -s nullglob

claims=("$run/state/claims/"*.attempt.json)

[[ ${#claims[@]} -eq 1 ]] || {
    echo "Expected exactly one fictional claim" >&2
    exit 1
}

attempt="${claims[0]}"
locks="$run/state/locks"

cargo run --offline --locked \
    -p pauli-submit \
    --example pilot_posttrade -- \
    inspect "$attempt" "$locks" \
    > "$run/inspect.json"

cargo run --offline --locked \
    -p pauli-submit \
    --example pilot_posttrade -- \
    audit \
    "$attempt" \
    "$locks" \
    "$run/state/evidence.json" \
    > "$run/audit.json"

for n in 1 2; do
    cargo run --offline --locked \
        -p pauli-submit \
        --example pilot_posttrade -- \
        verify "$attempt" "$locks" \
        > "$run/verify-$n.json"
done

cmp \
    "$run/verify-1.json" \
    "$run/verify-2.json"

python3 - "$run" <<'PY'
import json
import sys
from pathlib import Path

run = Path(sys.argv[1])

audit = json.loads(
    (run / "audit.json").read_text()
)

verified = json.loads(
    (run / "verify-1.json").read_text()
)

for report in (audit, verified):
    assert report["mode"] == "OfflineOnly"

    assert report["submission_requests"] == 0

    assert report["cancellation_requests"] == 0

    assert report["trading_authorized"] is False

    assert report["details"]["audit"]["terminal_ready"]

    assert report["details"]["wallet_reconciled"] is False

assert not audit["details"]["completion_verified"]

assert verified["details"]["completion_verified"]

assert audit["details"]["cash"] == verified["details"]["cash"]

print("Offline post-trade audit and repeat recovery passed.")
PY

cat "$run/verify-1.json"
