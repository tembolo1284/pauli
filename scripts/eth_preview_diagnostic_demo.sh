#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
export CARGO_NET_OFFLINE=true
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
run() {
    cargo run --quiet --offline --locked -p pauli-intent \
        --example eth_preview_diagnostic -- "$@"
}
for kind in passive-buy ioc-buy passive-sell ioc-sell; do
    case "$kind" in
        passive-buy) amount=50; bps=8; bound=3550.00 ;;
        ioc-buy) amount=25; bps=3; bound=3550.00 ;;
        passive-sell) amount=0.004; bps=5; bound=3400.00 ;;
        ioc-sell) amount=0.004; bps=3; bound=3400.00 ;;
    esac
    first="$work/$kind.json"
    second="$work/$kind-repeat.json"
    run --offline "$kind" "$amount" "$bps" "$bound" "$first"
    run --verify "$first"
    run --offline "$kind" "$amount" "$bps" "$bound" "$second"
    cmp "$first" "$second"
    before=$(sha256sum "$first")
    if run --offline "$kind" "$amount" "$bps" "$bound" "$first" >"$work/reject.log" 2>&1; then
        echo "Unexpected overwrite" >&2
        exit 1
    fi
    [[ "$(sha256sum "$first")" == "$before" ]]
    python3 - "$kind" "$first" <<'PY'
import json, sys
kind, path = sys.argv[1:]
r = json.load(open(path))["record"]
p = r["initial_plan"]
expected = {
    "passive-buy": (69945, 7076, 5000),
    "ioc-buy": (70024, 3534, 2500),
    "passive-sell": (70039, 2000, None),
    "ioc-sell": (69981, 2000, None),
}[kind]
assert (p["limit_ticks"], p["quantity_lots"], p["modeled_total_reserve_cents"]) == expected
assert p == r["final_plan"]
assert r["capture"]["source"] == "Fixture"
assert r["preview_request"]["product_id"] == "ETH-USD"
assert r["diagnostic_checks_passed"] is True
assert all(r[k] is False for k in ("venue_preview_verified","settled_inventory_verified","signature_verified","risk_approved","reservation_created","trading_authorized"))
assert r["submission_requests"] == 0
print(f"{kind}: exact plan {expected}, deterministic evidence, overwrite refused")
PY
done
echo "OFFLINE ETH PREVIEW DIAGNOSTIC PASSED"
echo "No authenticated venue access, submissions, reservations or cancellations."
