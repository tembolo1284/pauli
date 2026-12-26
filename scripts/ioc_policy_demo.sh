#!/usr/bin/env bash
# Deterministic fixture-only marketable limit planning. No authentication.
set -euo pipefail
umask 077
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
export CARGO_NET_OFFLINE=true
export PYTHONDONTWRITEBYTECODE=1
run="$(mktemp -d)"
trap 'rm -rf -- "$run"' EXIT
plan() {
    cargo run --quiet --offline --locked -p pauli-intent \
        --example ioc_policy -- --offline \
        --budget-usd "$1" --slippage-bps "$2" --ceiling-usd "$3"
}
plan 25 2 46930 > "$run/pilot.json"
plan 100 12 47000 > "$run/large.json"
plan 100 12 47000 > "$run/repeat.json"
plan 1000 50 48000 > "$run/max.json"
plan 25 2 46919 > "$run/capped.json"
plan 25 0 47000 > "$run/ask.json"
cmp "$run/large.json" "$run/repeat.json"

for scenario in '1000.01 2 47000' '25 51 47000' '25 2 46917.99' '25 2 46918.001'; do
    read -r budget bps ceiling <<< "$scenario"
    if plan "$budget" "$bps" "$ceiling" > "$run/refused.json" 2> "$run/refused.err"; then
        echo "ERROR: unsafe plan accepted: $scenario" >&2
        exit 1
    fi
    test ! -s "$run/refused.json"
done
if cargo run --quiet --offline --locked -p pauli-intent --example ioc_policy \
    -- --live --budget-usd 25 --slippage-bps 2 --ceiling-usd 47000 \
    > "$run/refused.json" 2> "$run/refused.err"; then
    echo "ERROR: live mode accepted" >&2
    exit 1
fi
test ! -s "$run/refused.json"

python3 - "$run" <<'PY'
import json
import sys
from pathlib import Path

root = Path(sys.argv[1])
for name, limit, lots, reserve, capped in (
    ("pilot", "46927.38", 52741, 2500, False),
    ("large", "46974.30", 210753, 9999, False),
    ("max", "47152.59", 2099757, 100000, False),
    ("capped", "46919.00", 52750, 2500, True),
    ("ask", "46918.00", 52751, 2500, False),
):
    p = json.loads((root / f"{name}.json").read_text())
    assert p["schema"] == "pauli.offline-ioc-buy-plan.v1"
    assert p["mode"] == "OfflineOnly"
    assert p["limit_usd"] == limit
    assert p["quantity_lots"] == lots
    assert p["modeled_total_reserve_cents"] == reserve <= p["modeled_budget_cents"]
    assert p["ceiling_constrained"] is capped
    assert p["submission_requests"] == 0
    for key in ("venue_preview_verified", "risk_approved", "reservation_created", "trading_authorized"):
        assert p[key] is False
    print(f"{name}: limit={limit} lots={lots} reserve_cents={reserve} ceiling_constrained={capped}")
PY
sha256sum "$run/large.json" "$run/repeat.json"
echo "OFFLINE CONFIGURABLE IOC POLICY PASSED"
echo "No venue connections, orders, risk approvals, reservations, or submissions."
