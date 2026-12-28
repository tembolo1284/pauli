#!/usr/bin/env bash
set -euo pipefail
umask 077
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
export CARGO_NET_OFFLINE=true
run=$(mktemp -d)
trap 'rm -rf -- "$run"' EXIT
diagnostic() {
    cargo run --quiet --offline --locked -p pauli-intent --example sell_preview_diagnostic -- "$@"
}
refuse() {
    if diagnostic "$@" > "$run/refused.log" 2>&1; then
        echo "ERROR: unexpected acceptance" >&2
        exit 1
    fi
}
for kind in passive ioc; do
    diagnostic --offline "$kind" 0.001 2 46000 "$run/$kind.json"
    diagnostic --verify "$run/$kind.json"
    diagnostic --offline "$kind" 0.001 2 46000 "$run/$kind-repeat.json"
    cmp "$run/$kind.json" "$run/$kind-repeat.json"
    refuse --offline "$kind" 0.001 2 46000 "$run/$kind.json"
    cmp "$run/$kind.json" "$run/$kind-repeat.json"
done
refuse --offline ioc 0.00150001 2 46000 "$run/invalid.json"
refuse --offline ioc 0.001 2 47000 "$run/invalid.json"
refuse --offline passive 0.001 51 46000 "$run/invalid.json"
refuse --live passive 0.001 2 46000 "$run/invalid.json"
test ! -e "$run/invalid.json"
python3 - "$run" <<'PY'
import json
import sys
from decimal import Decimal
from pathlib import Path
root = Path(sys.argv[1])
for kind in ("passive", "ioc"):
    envelope = json.loads((root / f"{kind}.json").read_text())
    record = envelope["record"]
    assert record["schema"] == "pauli.spot-sell-preview-diagnostic.v1"
    assert record["capture"]["source"] == "Fixture"
    assert record["preview_request"]["side"] == "SELL"
    assert record["initial_plan"]["quantity_lots"] == 100000
    assert record["submission_requests"] == 0
    assert not record["risk_approved"] and not record["trading_authorized"]
    assert not record["reservation_created"] and not record["settled_inventory_verified"]
    estimate = record["estimate"]
    assert Decimal(estimate["estimated_net_usd"]) + Decimal(estimate["estimated_commission_usd"]) == Decimal(estimate["estimated_gross_usd"])
    assert record["diagnostic_checks_passed"]
envelope["record"]["capture"]["controls"]["base_size"] = "0.0011"
(root / "altered.json").write_text(json.dumps(envelope))
PY
refuse --verify "$run/altered.json"
sha256sum "$run/"{passive,passive-repeat,ioc,ioc-repeat}.json
echo "OFFLINE SELL PREVIEW DIAGNOSTIC PASSED"
echo "No authenticated venue connections, reservations or submissions."
