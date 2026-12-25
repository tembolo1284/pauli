#!/usr/bin/env bash
# Synthetic process-restart demonstration. No venue access.
set -euo pipefail
umask 077
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
export CARGO_NET_OFFLINE=true
export PYTHONDONTWRITEBYTECODE=1

RUN="$(mktemp -d)"
trap 'rm -rf -- "$RUN"' EXIT

manifest=integrations/riskrt/Cargo.toml
call() {
    cargo run --quiet --offline --locked --manifest-path "$manifest" \
        --example passive_risk_binding -- "$@"
}

for scenario in 'pilot 25 5 47000' 'large 100 12 47000' 'join 1000 0 47000'; do
    read -r name budget offset ceiling <<< "$scenario"
    root="$RUN/$name"
    call reserve "$root" "$budget" "$offset" "$ceiling" > "$RUN/$name.reserved.json"
    call inspect "$root" "$budget" "$offset" "$ceiling" > "$RUN/$name.reopened.json"
    cmp "$RUN/$name.reserved.json" "$RUN/$name.reopened.json"
    journal="$root/fictional-passive-policy.riskj"
    before="$(sha256sum "$journal")"
    if call consume "$root" "$budget" "$offset" 48000 > "$RUN/refused.json" 2> "$RUN/refused.err"; then
        echo "altered ceiling unexpectedly accepted" >&2
        exit 1
    fi
    test ! -s "$RUN/refused.json"
    test "$before" = "$(sha256sum "$journal")"
    call consume "$root" "$budget" "$offset" "$ceiling" > "$RUN/$name.consumed.json"
    call inspect "$root" "$budget" "$offset" "$ceiling" > "$RUN/$name.recovered.json"
    cmp "$RUN/$name.consumed.json" "$RUN/$name.recovered.json"
    before="$(sha256sum "$journal")"
    if call consume "$root" "$budget" "$offset" "$ceiling" > "$RUN/refused.json" 2> "$RUN/refused.err"; then
        echo "duplicate consumption unexpectedly accepted" >&2
        exit 1
    fi
    test ! -s "$RUN/refused.json"
    test "$before" = "$(sha256sum "$journal")"
done

python3 - "$RUN" <<'PY'
import json
from pathlib import Path
import sys

root = Path(sys.argv[1])
for name, budget in (("pilot", 2500), ("large", 10000), ("join", 100000)):
    a = json.loads((root / f"{name}.reserved.json").read_text())
    b = json.loads((root / f"{name}.consumed.json").read_text())
    assert a["risk_state"] == "Reserved"
    assert b["risk_state"] == "Consumed"
    assert a["binding_id"] == b["binding_id"]
    assert a["intent_fingerprint"] == b["intent_fingerprint"]
    assert a["plan"] == b["plan"]
    assert b["plan"]["modeled_budget_cents"] == budget
    assert 0 < a["reserved_usd_cents"] == b["reserved_usd_cents"] <= budget
    assert b["reserved_usd_cents"] == b["plan"]["modeled_total_reserve_cents"]
    for receipt in (a, b):
        assert receipt["schema"] == "pauli.offline-passive-risk-receipt.v1"
        assert receipt["hold_retained"] is True
        assert receipt["trading_authorized"] is False
        assert receipt["venue_preview_verified"] is False
        assert all(receipt[k] == 0 for k in (
            "submission_requests", "ledger_postings", "reservation_releases",
        ))
    if name == "large":
        assert b["plan"]["limit_usd"] == "46861.68"
        assert b["plan"]["quantity_lots"] == 211260
        assert b["reserved_usd_cents"] == 9999
    print(f"{name}: budget={budget}, reserve={b['reserved_usd_cents']}, "
          f"limit={b['plan']['limit_usd']}, lots={b['plan']['quantity_lots']}")
PY
sha256sum "$RUN/large.consumed.json" "$RUN/large.recovered.json"
echo "DURABLE OFFLINE PASSIVE RISK BINDING PASSED"
echo "No venue connections, submission requests, ledger postings or reservation releases."
