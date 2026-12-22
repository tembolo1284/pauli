#!/usr/bin/env bash
set -euo pipefail

umask 077

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)"

cd -- "$ROOT"

source "$ROOT/scripts/coinbase_pilot_common.sh"

(( $# == 4 )) && [[ "$1" == --authorize-only ]] ||
    pilot_die "expected --authorize-only PRODUCT BUDGET_USD OPERATOR_LABEL"

product="$2"
budget="$3"
operator="$4"

pilot_require_product "$product"

pilot_require_budget "$budget"

[[ "$operator" =~ ^[A-Za-z0-9._-]{1,64}$ ]] ||
    pilot_die "invalid operator label"

root=artifacts/coinbase-pilot-prepare

check_inputs() {
    pilot_require_credentials

    pilot_require_artifact_root "$root"

    local tracked

    tracked="$(git ls-files -- "$root")" ||
        pilot_die "cannot check tracked artifacts"

    [[ -z "$tracked" ]] ||
        pilot_die "tracked preparation artifacts"
}

check_inputs

cargo build --offline --locked \
    -p pauli-intent \
    --example market_preview

cargo build --offline --locked \
    -p pauli-submit \
    --features live-trading \
    --example pilot_authorize \
    --example pilot_submit

check_inputs

mkdir -p -- "$root"

run="$(mktemp -d "$root/run-XXXXXXXX")"

evidence="$run/preview.json"

approval="$run/approved.json"

printf 'Preparation directory: %s\n' "$run"

printf 'Interactive local approval only. No order will be sent.\n'

cargo run --offline --locked \
    -p pauli-intent \
    --example market_preview -- \
    .env_dev \
    "$product" \
    --budget-usd \
    "$budget" \
    "$evidence"

check_inputs

[[ -d "$run" && ! -L "$run" &&
   -f "$evidence" && -s "$evidence" && ! -L "$evidence" ]] ||
    pilot_die "invalid preview evidence"

[[ ! -e "$approval" && ! -L "$approval" ]] ||
    pilot_die "approval path occupied"

cargo run --offline --locked \
    -p pauli-submit \
    --features live-trading \
    --example pilot_authorize -- \
    --authorize-budgeted \
    "$evidence" \
    "$product" \
    "$budget" \
    "$approval" \
    "$operator"

[[ -f "$approval" && -s "$approval" && ! -L "$approval" ]] ||
    pilot_die "invalid approval file"

(
    set -C
    printf 'approval-created\n' > "$run/result.txt"
)

printf 'Approval file: %s\n' "$approval"

printf 'Do not extend expiry. No order was submitted.\n'
