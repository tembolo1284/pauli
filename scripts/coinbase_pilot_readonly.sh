#!/usr/bin/env bash
set -euo pipefail
umask 077

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"

cd -- "$ROOT"

die() {
    printf 'Pilot observation refused: %s\n' "$1" >&2
    exit 1
}

if (( $# > 1 )); then
    die "expected at most one product: BTC-USD or ETH-USD"
fi

PRODUCT="${1:-BTC-USD}"

case "$PRODUCT" in
    BTC-USD|ETH-USD)
        ;;
    *)
        die "unsupported pilot product"
        ;;
esac

CREDENTIAL_FILE=.env_dev

source "$ROOT/scripts/coinbase_pilot_common.sh"
pilot_require_credentials

printf '=== Public product observation: %s ===\n' "$PRODUCT"

cargo run --offline --locked \
    -p pauli-coinbase \
    --example public_product \
    -- "$PRODUCT"

printf '\n=== Authenticated view-only account observation ===\n'

cargo run --offline --locked \
    -p pauli-coinbase \
    --example readonly_accounts \
    -- "$CREDENTIAL_FILE"

printf '\n%s\n' \
    "Read-only observations complete." \
    "No trading credentials were required." \
    "No preview, submission, cancellation, or transfer was requested." \
    "This is not a live-order readiness approval."
