#!/usr/bin/env bash
set -euo pipefail
umask 077

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"

cd -- "$ROOT"

die() {
    printf 'Pilot rehearsal refused: %s\n' "$1" >&2
    exit 1
}

(( $# == 4 )) ||
    die "expected PRODUCT BUDGET_USD CLAIM_DIR LOCK_DIR"

PRODUCT="$1"
BUDGET="$2"

case "$PRODUCT" in
    BTC-USD|ETH-USD)
        ;;
    *)
        die "unsupported pilot product"
        ;;
esac

[[ "$BUDGET" =~ ^([0-9]{1,2})(\.([0-9]{1,2}))?$ ]] ||
    die "budget requires unsigned USD with at most two decimals"

WHOLE="${BASH_REMATCH[1]}"
FRACTION="${BASH_REMATCH[3]:-}00"

CENTS=$(( 10#$WHOLE * 100 + 10#${FRACTION:0:2} ))

(( CENTS >= 1 && CENTS <= 2500 )) ||
    die "budget must be positive and at most 25.00 USD"

[[ -d "$3" && ! -L "$3" ]] ||
    die "existing claim directory required"

[[ -d "$4" && ! -L "$4" ]] ||
    die "existing lock directory required"

CLAIM_DIR="$(realpath -e -- "$3")"
LOCK_DIR="$(realpath -e -- "$4")"

[[ "$CLAIM_DIR" != "$LOCK_DIR" ]] ||
    die "claim and lock directories must be distinct"

ENV_FILE=.env_dev

[[ -f "$ENV_FILE" && ! -L "$ENV_FILE" ]] ||
    die "expected a local regular .env_dev file"

if git ls-files \
    --error-unmatch \
    -- "$ENV_FILE" >/dev/null 2>&1
then
    die ".env_dev is tracked by Git"
fi

git check-ignore -q -- "$ENV_FILE" ||
    die ".env_dev is not confirmed ignored by Git"

case "$(stat -c '%a' -- "$ENV_FILE")" in
    600|400)
        ;;
    *)
        die "restrict .env_dev permissions with chmod 600 .env_dev"
        ;;
esac

ARTIFACT_ROOT=artifacts/coinbase-pilot-rehearsal

[[ ! -L artifacts && ! -L "$ARTIFACT_ROOT" ]] ||
    die "artifact directories must not be symbolic links"

git check-ignore -q -- "$ARTIFACT_ROOT/" ||
    die "pilot artifact directory must be ignored by Git"

# Compile everything before creating time-sensitive evidence.

cargo build --offline --locked \
    -p pauli-intent \
    --example market_preview

cargo build --offline --locked \
    -p pauli-submit \
    --features live-trading \
    --example pilot_review

mkdir -p -- "$ARTIFACT_ROOT"

RUN="$(mktemp -d "$ARTIFACT_ROOT/run-XXXXXXXX")"

EVIDENCE="$RUN/preview.json"

printf 'Run directory: %s\n' "$RUN"
printf 'Product: %s; modeled cash budget: %s USD\n' \
    "$PRODUCT" "$BUDGET"

cargo run --offline --locked \
    -p pauli-intent \
    --example market_preview \
    -- "$ENV_FILE" "$PRODUCT" \
       --budget-usd "$BUDGET" "$EVIDENCE"

[[ -f "$EVIDENCE" && ! -L "$EVIDENCE" ]] ||
    die "preview evidence was not created"

cargo run --offline --locked \
    -p pauli-submit \
    --features live-trading \
    --example pilot_review \
    -- --rehearse \
       "$EVIDENCE" \
       "$PRODUCT" \
       "$BUDGET" \
       "$ENV_FILE" \
       "$CLAIM_DIR" \
       "$LOCK_DIR" \
    | tee "$RUN/rehearsal.json"

printf 'passed\n' > "$RUN/result.txt"

printf '\nREAD-ONLY PILOT REHEARSAL PASSED\n'

printf 'Evidence: %s\n' "$RUN"

printf 'No live order approval, submission or cancellation requested.\n'
