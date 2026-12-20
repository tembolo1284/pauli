#!/usr/bin/env bash
set -euo pipefail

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

[[ -f "$CREDENTIAL_FILE" && ! -L "$CREDENTIAL_FILE" ]] ||
    die "expected a local regular .env_dev file"

if git ls-files \
    --error-unmatch \
    -- "$CREDENTIAL_FILE" >/dev/null 2>&1
then
    die ".env_dev is tracked by Git"
fi

git check-ignore -q -- "$CREDENTIAL_FILE" ||
    die ".env_dev is not confirmed ignored by Git"

MODE="$(stat -c '%a' -- "$CREDENTIAL_FILE")"

case "$MODE" in
    600|400)
        ;;
    *)
        die "restrict .env_dev permissions with chmod 600 .env_dev"
        ;;
esac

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
