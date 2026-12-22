#!/usr/bin/env bash

# Fictional completion -> deterministic handoff
# -> independent inspection.

set -euo pipefail

umask 077

cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

root="artifacts/coinbase-execution-export-demo"

git check-ignore -q -- "$root/" || exit 1

[[ -z "$(git ls-files -- "$root")" ]] || exit 1

[[ ! -L artifacts && ! -L "$root" ]] || exit 1

mkdir -p -- "$root"

run="$(mktemp -d "$root/run-XXXXXXXX")"

echo "Offline export directory: $run"

cargo run --offline --locked \
    -p pauli-submit \
    --example complete_order -- \
    demo "$run/state" \
    > "$run/demo.log"

shopt -s nullglob

claims=("$run/state/claims/"*.attempt.json)

[[ ${#claims[@]} -eq 1 ]] || exit 1

attempt="${claims[0]}"

locks="$run/state/locks"

for copy in 1 2; do
    cargo run --offline --locked \
        -p pauli-submit \
        --example execution_export -- \
        export \
        "$attempt" \
        "$locks" \
        "$run/export-$copy.json"
done

cmp \
    "$run/export-1.json" \
    "$run/export-2.json"

cargo run --offline --locked \
    -p pauli-submit \
    --example execution_export -- \
    verify \
    "$attempt" \
    "$locks" \
    "$run/export-1.json"

python3 scripts/inspect_execution_exports.py \
    --mode OfflineOnly \
    "$run/export-1.json" \
    "$run/export-2.json" \
    > "$run/summary.json"

python3 - "$run/summary.json" <<'PY'
import json
import sys
from pathlib import Path

result = json.loads(
    Path(sys.argv[1]).read_text()
)

assert result["mode"] == "OfflineOnly"

assert result["unique_exports"] == 1

assert result["duplicate_exports"] == 1

assert result["groups"][0]["execution_count"] == 2

assert result["groups"][0]["filled_base"] == "0.01"

assert result["groups"][0]["gross_quote"] == "0.99985"

assert result["accounting_posted"] is False

assert result["trading_authorized"] is False

print("DETERMINISTIC EXECUTION EXPORT PASSED")
PY

cat "$run/summary.json"
