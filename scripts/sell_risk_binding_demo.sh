#!/usr/bin/env bash
# Separate processes, fictional inventory, no external venue.
set -euo pipefail
umask 077
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
export CARGO_NET_OFFLINE=true
run=$(mktemp -d)
trap 'rm -rf -- "$run"' EXIT
call() {
    cargo run --quiet --offline --locked --manifest-path integrations/riskrt/Cargo.toml \
        --example sell_risk_binding -- "$@"
}
for kind in passive ioc; do
    root="$run/$kind"
    call reserve "$root" "$kind" 0.001 5 46000 > "$run/$kind.reserved.json"
    call inspect "$root" "$kind" 0.001 5 46000 > "$run/reopened.json"
    cmp "$run/$kind.reserved.json" "$run/reopened.json"
    journal="$root/fictional-sell.riskj"
    before=$(sha256sum "$journal")
    if call consume "$root" "$kind" 0.001 5 45000 > "$run/refused.json" 2> "$run/refused.err"; then
        echo "Altered floor unexpectedly accepted" >&2; exit 1
    fi
    test ! -s "$run/refused.json"
    test "$before" = "$(sha256sum "$journal")"
    call consume "$root" "$kind" 0.001 5 46000 > "$run/$kind.consumed.json"
    call inspect "$root" "$kind" 0.001 5 46000 > "$run/reopened.json"
    cmp "$run/$kind.consumed.json" "$run/reopened.json"
    before=$(sha256sum "$journal")
    if call consume "$root" "$kind" 0.001 5 46000 > "$run/refused.json" 2> "$run/refused.err"; then
        echo "Duplicate consume unexpectedly accepted" >&2; exit 1
    fi
    test ! -s "$run/refused.json"
    test "$before" = "$(sha256sum "$journal")"
done
python3 - "$run" <<'PY'
import json
from pathlib import Path
import sys
root = Path(sys.argv[1])
for kind in ("passive", "ioc"):
    a, b = [json.loads((root / f"{kind}.{state}.json").read_text()) for state in ("reserved", "consumed")]
    assert a["risk_state"] == "Reserved" and b["risk_state"] == "Consumed"
    assert a["binding_id"] == b["binding_id"] and a["plan"] == b["plan"]
    for r in (a, b):
        assert r["hold_retained"] is True and r["trading_authorized"] is False
        assert r["reserved_sell_lots"] == 100000 and r["reserved_usd_cents"] == 0
        assert all(r[k] == 0 for k in ("submission_requests", "ledger_postings", "reservation_releases"))
    print(f"{kind}: reserved and consumed {b['reserved_sell_lots']} BTC lots; hold retained")
PY
echo "DURABLE OFFLINE SELL RISK BINDING PASSED"
echo "No venue connections, submissions, ledger postings or reservation releases."
