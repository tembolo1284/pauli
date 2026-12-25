#!/usr/bin/env bash
# Deterministic fixture-only budget and price-policy demonstration.
set -euo pipefail
umask 077
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
export CARGO_NET_OFFLINE=true
export PYTHONDONTWRITEBYTECODE=1

RUN="$(mktemp -d)"
trap 'rm -rf -- "$RUN"' EXIT

plan() {
    cargo run --quiet --offline --locked -p pauli-intent \
        --example passive_policy -- --offline \
        --budget-usd "$1" --offset-bps "$2" --ceiling-usd "$3"
}

plan 25.00 5 47000 > "$RUN/pilot.json"
plan 100.00 12 47000 > "$RUN/large.json"
plan 100.00 12 47000 > "$RUN/repeat.json"
plan 10.00 0 47000 > "$RUN/join.json"
cmp "$RUN/large.json" "$RUN/repeat.json"

for args in "1000.01 5 47000" "25 51 47000" "25 5 46894.52"; do
    read -r budget offset ceiling <<< "$args"
    if plan "$budget" "$offset" "$ceiling" > "$RUN/refusal.json" 2> "$RUN/refusal.err"; then
        echo "unexpected acceptance: $args" >&2
        exit 1
    fi
    test ! -s "$RUN/refusal.json"
done

if cargo run --quiet --offline --locked -p pauli-intent \
    --example passive_policy -- --live --budget-usd 25 \
    --offset-bps 5 --ceiling-usd 47000 > "$RUN/live.json" 2> "$RUN/live.err"; then
    echo "unexpected live-mode acceptance" >&2
    exit 1
fi
test ! -s "$RUN/live.json"

python3 - "$RUN" <<'PY'
import json
from pathlib import Path
import sys

root = Path(sys.argv[1])
for name, price, lots, reserve in (
    ("pilot", "46894.53", 52778, 2500),
    ("large", "46861.68", 211260, 9999),
    ("join", "46917.99", 21100, 1000),
):
    p = json.loads((root / f"{name}.json").read_text())
    assert p["schema"] == "pauli.offline-passive-buy-plan.v1"
    assert p["mode"] == "OfflineOnly"
    assert p["limit_usd"] == price
    assert p["quantity_lots"] == lots
    assert p["modeled_total_reserve_cents"] == reserve
    assert p["modeled_total_reserve_cents"] <= p["modeled_budget_cents"]
    assert all(p[k] is False for k in (
        "risk_approved", "reservation_created", "trading_authorized",
        "venue_preview_verified",
    ))
    assert p["submission_requests"] == 0
    print(f"{name}: budget={p['modeled_budget_cents']} cents, "
          f"offset={p['offset_bps']} bps, limit={price}, lots={lots}, "
          f"reserve={reserve} cents")
PY
sha256sum "$RUN/large.json" "$RUN/repeat.json"
echo "OFFLINE PASSIVE POLICY PASSED"
echo "No venue connections, risk approvals, reservations or submission requests."
