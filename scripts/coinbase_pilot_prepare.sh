#!/usr/bin/env bash
set -euo pipefail
umask 077

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"

cd -- "$ROOT"

source "$ROOT/scripts/coinbase_pilot_common.sh"

(( $# == 4 )) && [[ "$1" == "--authorize-only" ]] ||
    pilot_die "expected --authorize-only PRODUCT BUDGET_USD OPERATOR_LABEL"

PRODUCT="$2"
BUDGET="$3"
OPERATOR="$4"

pilot_require_product "$PRODUCT"

pilot_require_budget "$BUDGET"

[[ "$OPERATOR" =~ ^[A-Za-z0-9._-]{1,64}$ ]] ||
    pilot_die "invalid operator audit label"

pilot_require_credentials

ARTIFACT_ROOT=artifacts/coinbase-pilot-prepare

pilot_require_artifact_root "$ARTIFACT_ROOT"

# Prebuild all components before starting the evidence clock.

cargo build --offline --locked \
    -p pauli-intent \
    --example market_preview

cargo build --offline --locked \
    -p pauli-submit \
    --features live-trading \
    --example pilot_authorize \
    --example pilot_submit

mkdir -p -- "$ARTIFACT_ROOT"

RUN="$(mktemp -d "$ARTIFACT_ROOT/run-XXXXXXXX")"

EVIDENCE="$RUN/preview.json"
APPROVAL="$RUN/approved.json"

printf 'Preparation directory: %s\n' "$RUN"

printf '%s\n' \
    "This command may create a local live approval," \
    "but cannot send an order."

cargo run --offline --locked \
    -p pauli-intent \
    --example market_preview \
    -- .env_dev \
       "$PRODUCT" \
       --budget-usd \
       "$BUDGET" \
       "$EVIDENCE"

[[ -f "$EVIDENCE" && ! -L "$EVIDENCE" ]] ||
    pilot_die "preview evidence was not created"

cargo run --offline --locked \
    -p pauli-submit \
    --features live-trading \
    --example pilot_authorize \
    -- --authorize-budgeted \
       "$EVIDENCE" \
       "$PRODUCT" \
       "$BUDGET" \
       "$APPROVAL" \
       "$OPERATOR"

[[ -f "$APPROVAL" && ! -L "$APPROVAL" ]] ||
    pilot_die "approval was not created"

printf 'approval-created\n' > "$RUN/result.txt"

printf '\nApproval file: %s\n' "$APPROVAL"

printf 'Approval expires shortly; do not extend it manually.\n'

printf 'No order was submitted.\n'
