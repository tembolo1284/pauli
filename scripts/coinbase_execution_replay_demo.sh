#!/usr/bin/env bash

set -euo pipefail

umask 077

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"

cd "$ROOT"

export PYTHONDONTWRITEBYTECODE=1

RUN="$(mktemp -d)"

trap 'rm -rf -- "$RUN"' EXIT

FIX="crates/pauli-submit/fixtures/execution-export-v1.json"

ARGS=(
    --mode OfflineOnly
    --portfolio-id paper-portfolio-001
    --product-id BTC-USD
)

python3 scripts/replay_execution_exports.py \
    build \
    "${ARGS[@]}" \
    --receipt "$RUN/one.json" \
    "$FIX"

python3 scripts/replay_execution_exports.py \
    build \
    "${ARGS[@]}" \
    --receipt "$RUN/two.json" \
    "$FIX" \
    "$FIX"

cmp "$RUN/one.json" "$RUN/two.json"

python3 scripts/replay_execution_exports.py \
    verify \
    "${ARGS[@]}" \
    --receipt "$RUN/one.json" \
    "$FIX"

echo "OFFLINE EXECUTION REPLAY PASSED"

echo "No credentials, ledger postings or order requests."
