#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
run() {
    cargo run --offline --locked --quiet -p pauli-intent --example spot_contract -- "$@"
}
for product in BTC-USD ETH-USD; do
    run --offline "$product" > "$tmp/$product.json"
    run --offline "$product" > "$tmp/repeat.json"
    cmp "$tmp/$product.json" "$tmp/repeat.json"
    cat "$tmp/$product.json"
done
for product in SOL-USD ADA-USD XRP-USD LINK-USD ETH-PERP; do
    if run --offline "$product" >/dev/null 2>&1; then
        echo "Unexpected product admission: $product" >&2
        exit 1
    fi
done
if run --live ETH-USD >/dev/null 2>&1; then
    echo "Unexpected non-offline admission" >&2
    exit 1
fi
echo "OFFLINE SPOT PRODUCT CONTRACT PASSED"
echo "No authenticated requests, risk reservations or execution."
