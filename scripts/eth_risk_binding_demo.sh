#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
export CARGO_NET_OFFLINE=true
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
manifest=integrations/riskrt/Cargo.toml
cargo test --offline --locked --manifest-path "$manifest" --test eth_binding
run() {
    cargo run --quiet --offline --locked --manifest-path "$manifest" \
        --example eth_risk_binding -- "$@"
}
for kind in passive-buy ioc-buy passive-sell ioc-sell; do
    root="$work/$kind"
    run reserve "$root" "$kind" > "$work/reserved.json"
    run inspect "$root" "$kind" > "$work/recovered.json"
    cmp "$work/reserved.json" "$work/recovered.json"
    run consume "$root" "$kind" > "$work/consumed.json"
    run inspect "$root" "$kind" > "$work/recovered.json"
    cmp "$work/consumed.json" "$work/recovered.json"
    journal="$root/fictional-eth.riskj"
    before=$(sha256sum "$journal")
    if run consume "$root" "$kind" > "$work/duplicate.json" 2>"$work/refusal.log"; then
        echo "Unexpected second consumption" >&2
        exit 1
    fi
    [[ "$(sha256sum "$journal")" == "$before" ]]
    python3 - "$kind" "$work/reserved.json" "$work/consumed.json" <<'PY'
import json, sys
kind, reserved, consumed = sys.argv[1:]
a, b = (json.load(open(p)) for p in (reserved, consumed))
expected = {
    "passive-buy": (5000, 0, 7076),
    "ioc-buy": (2500, 0, 3534),
    "passive-sell": (0, 2000, 0),
    "ioc-sell": (0, 2000, 0),
}[kind]
assert a["risk_state"] == "Reserved"
assert b["risk_state"] == "Consumed"
for doc in (a, b):
    assert doc["product_id"] == "ETH-USD"
    assert doc["mode"] == "OfflineOnly"
    assert doc["hold_retained"] is True
    assert doc["trading_authorized"] is False
    assert doc["venue_preview_verified"] is False
    assert all(doc[k] == 0 for k in ("submission_requests", "ledger_postings", "reservation_releases"))
    assert tuple(doc[k] for k in ("reserved_usd_cents", "reserved_sell_lots", "pending_buy_lots")) == expected
print(f"{kind}: exact hold {expected}, identical recovered receipt, duplicate refused")
PY
done
echo "ETH FIXTURE RISK BINDING PASSED"
echo "No venue access, order submissions, postings or reservation releases."
