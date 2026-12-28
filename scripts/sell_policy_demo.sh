#!/usr/bin/env bash
# Fictional market and inventory only.
set -euo pipefail
umask 077
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
export CARGO_NET_OFFLINE=true
run="$(mktemp -d)"
trap 'rm -rf -- "$run"' EXIT
plan() {
    cargo run --quiet --offline --locked -p pauli-intent \
        --example sell_policy -- "$@"
}
plan --offline passive 0.001 5 46000 > "$run/passive.json"
plan --offline ioc 0.001 2 46000 > "$run/ioc.json"
plan --offline ioc 0.001 2 46000 > "$run/repeat.json"
plan --offline ioc 0.0015 2 46915 > "$run/floor.json"
cmp "$run/ioc.json" "$run/repeat.json"
for args in '--offline ioc 0.00150001 2 46000' '--offline ioc 0.001 51 46000' \
    '--offline ioc 0.001 2 46918' '--offline passive 0.001 5 47000' \
    '--live ioc 0.001 2 46000'; do
    read -r -a words <<< "$args"
    if plan "${words[@]}" > "$run/refused.json" 2> "$run/refused.err"; then
        echo "Unexpected acceptance: $args" >&2
        exit 1
    fi
    test ! -s "$run/refused.json"
done
python3 - "$run" <<'PY'
import json
import sys
from decimal import Decimal as D
from pathlib import Path
root = Path(sys.argv[1])
for name, limit, lots, capped in (
    ("passive", "46941.46", 100000, False),
    ("ioc", "46908.61", 100000, False),
    ("floor", "46915.00", 150000, True),
):
    p = json.loads((root / f"{name}.json").read_text())
    assert p["side"] == "SELL" and p["mode"] == "OfflineOnly"
    assert p["limit_usd"] == limit and p["quantity_lots"] == lots
    assert p["floor_constrained"] is capped
    assert p["remaining_available_whole_lots"] + lots == 150000
    gross = D(p["limit_notional_usd"])
    assert gross == D(limit) * D(p["base_size"])
    assert D(p["modeled_fee_usd"]) == gross * D("0.01")
    assert D(p["modeled_net_usd"]) == gross * D("0.99")
    assert p["submission_requests"] == 0
    assert not any(p[k] for k in ("venue_preview_verified", "risk_approved", "reservation_created", "trading_authorized"))
    print(f"{name}: limit={limit} lots={lots} modeled_net={p['modeled_net_usd']}")
PY
echo "OFFLINE BTC-USD SELL POLICIES PASSED"
echo "No venue connections, approvals, reservations or orders."
