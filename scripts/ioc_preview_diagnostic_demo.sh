#!/usr/bin/env bash
# Separate-process offline IOC preview replay. No authenticated dispatch.
set -euo pipefail
umask 077
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
export CARGO_NET_OFFLINE=true
export PYTHONDONTWRITEBYTECODE=1
run="$(mktemp -d)"
trap 'rm -rf -- "$run"' EXIT

diagnostic() {
    cargo run --quiet --offline --locked -p pauli-intent \
        --example ioc_preview_diagnostic -- "$@"
}
refuse() {
    if diagnostic "$@" > "$run/refused.log" 2>&1; then
        echo "ERROR: unexpected acceptance: $*" >&2
        exit 1
    fi
}
for scenario in '25 2 46930 pilot' '50 2 47000 fifty' '100 12 47000 large' \
                '1000 0 47000 max' '25 2 46919 capped'; do
    read -r budget bps ceiling name <<< "$scenario"
    diagnostic --offline "$budget" "$bps" "$ceiling" "$run/$name.json"
    diagnostic --verify "$run/$name.json"
done
diagnostic --offline 100 12 47000 "$run/repeat.json"
cmp "$run/large.json" "$run/repeat.json"
refuse --offline 100 12 47000 "$run/large.json"
cmp "$run/large.json" "$run/repeat.json"
refuse --offline 1000.01 2 47000 "$run/invalid.json"
refuse --offline 25 51 47000 "$run/invalid.json"
refuse --offline 25 2 46917.99 "$run/invalid.json"
refuse --offline 25 2 46918.001 "$run/invalid.json"
test ! -e "$run/invalid.json"
refuse --live 25 2 47000 "$run/invalid.json"
test ! -e "$run/invalid.json"

python3 - "$run" <<'PY'
import json
import sys
from pathlib import Path

root = Path(sys.argv[1])
for name, budget in (("pilot", 2500), ("fifty", 5000), ("large", 10000),
                     ("max", 100000), ("capped", 2500)):
    record = json.loads((root / f"{name}.json").read_text())["record"]
    plan = record["initial_plan"]
    final = record["final_plan"]
    assert record["schema"] == "pauli.ioc-preview-diagnostic.v1"
    assert record["capture"]["source"] == "Fixture"
    assert record["preview_response_checks_passed"]
    assert record["diagnostic_checks_passed"]
    assert plan["modeled_budget_cents"] == budget
    assert plan["modeled_total_reserve_cents"] <= budget
    for field in ("bid_usd", "ask_usd", "limit_usd", "quantity_lots"):
        assert plan[field] == final[field]
    req = record["preview_request"]
    assert set(req) == {"product_id", "side", "retail_portfolio_id", "order_configuration"}
    assert req["order_configuration"] == {
        "sor_limit_ioc": {"base_size": plan["base_size"], "limit_price": plan["limit_usd"]}
    }
    assert record["submission_requests"] == 0
    for field in ("venue_preview_verified", "risk_approved", "reservation_created",
                  "trading_authorized", "signature_verified"):
        assert record[field] is False
large = json.loads((root / "large.json").read_text())
assert large["record"]["initial_plan"]["quantity_lots"] == 210753
assert large["record"]["initial_plan"]["limit_usd"] == "46974.30"
large["record"]["preview_request"]["order_configuration"]["sor_limit_ioc"]["limit_price"] = "1"
(root / "altered.json").write_text(json.dumps(large))
PY
refuse --verify "$run/altered.json"
sha256sum "$run/large.json" "$run/repeat.json"
echo "OFFLINE CONFIGURABLE IOC PREVIEW DIAGNOSTIC PASSED"
echo "No venue connections, reservations, orders, or submissions."
