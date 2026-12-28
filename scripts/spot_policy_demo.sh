#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
run() {
    cargo run --offline --locked --quiet -p pauli-intent --example spot_policy -- "$@"
}
check() {
    local product=$1 kind=$2 amount=$3 bps=$4 bound=$5
    run --offline "$product" "$kind" "$amount" "$bps" "$bound" > "$tmp/first.json"
    run --offline "$product" "$kind" "$amount" "$bps" "$bound" > "$tmp/repeat.json"
    cmp "$tmp/first.json" "$tmp/repeat.json"
    python3 - "$tmp/first.json" "$product" "$kind" <<'PYTHON'
import json, sys
d = json.load(open(sys.argv[1]))
p = d["plan"]
assert d["source"] == "SyntheticFixture"
assert p["product_id"] == sys.argv[2]
assert p["side"] == sys.argv[3].split("-")[1].upper()
assert p["order_policy"] == ("post-only-gtc" if sys.argv[3].startswith("passive") else "marketable-limit-ioc")
assert p["mode"] == "OfflineOnly"
assert all(p[k] is False for k in ("venue_preview_verified", "risk_approved", "reservation_created", "trading_authorized"))
assert p["submission_requests"] == 0
print(f'{p["product_id"]} {sys.argv[3]} limit={p["limit_usd"]} lots={p["quantity_lots"]}')
PYTHON
}
for product in BTC-USD ETH-USD; do
    if [[ $product == BTC-USD ]]; then
        ceiling=47000.00 floor=46000.00 size=0.001
    else
        ceiling=3550.00 floor=3400.00 size=0.006
    fi
    check "$product" passive-buy 50 5 "$ceiling"
    check "$product" ioc-buy 50 2 "$ceiling"
    check "$product" passive-sell "$size" 5 "$floor"
    check "$product" ioc-sell "$size" 2 "$floor"
done
refuse() {
    if run "$@" >"$tmp/refused.json" 2>"$tmp/refused.log"; then
        echo "Unexpected admission: $*" >&2
        exit 1
    fi
    [[ ! -s "$tmp/refused.json" ]]
}
for product in SOL-USD ADA-USD XRP-USD LINK-USD ETH-PERP; do
    refuse --offline "$product" ioc-buy 25 2 3550.00
done
refuse --live ETH-USD ioc-buy 25 2 3550.00
refuse --offline ETH-USD ioc-buy 25 2 3500.10
refuse --offline ETH-USD passive-sell 0.010001 5 3400.00
refuse --offline ETH-USD ioc-sell 0.006 2 3500.15
echo "OFFLINE PRODUCT-SCOPED SPOT POLICIES PASSED"
echo "No authenticated requests, reservations or execution."
