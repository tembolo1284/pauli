#!/usr/bin/env bash
set -euo pipefail
umask 077

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"

cd -- "$ROOT"

source "$ROOT/scripts/coinbase_pilot_common.sh"

(( $# == 0 )) ||
    pilot_die "key verification accepts no arguments"

pilot_require_credentials

cargo run --offline --locked \
    -p pauli-submit \
    --features live-trading \
    --example live_key_check \
    -- .env_dev

printf '\nTRADING KEY VERIFICATION COMPLETE\n'

printf 'No execution approval or order creation requested.\n'
