#!/usr/bin/env bash
# Separate synthetic processes. No credentials, live journals or network use.
set -euo pipefail
umask 077
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
export CARGO_NET_OFFLINE=true
run="$(mktemp -d)"
trap 'rm -rf -- "$run"' EXIT
manifest=integrations/riskrt/Cargo.toml
call() {
    cargo run --quiet --offline --locked --manifest-path "$manifest" \
        --example preview_authorization -- "$@"
}
for budget in 25 100 1000; do
    diagnostic="$run/$budget.json"
    cargo run --quiet --offline --locked -p pauli-intent --example passive_preview \
        -- --offline "$budget" 12 47000 "$diagnostic" > "$run/preview.txt"
    digest="$(sed -n 's/^diagnostic_sha256=//p' "$run/preview.txt")"
    [[ "$digest" =~ ^[0-9a-f]{64}$ ]]
    root="$run/fixture-$budget"
    args=("$root" "$diagnostic" "$digest" "$budget" 12 47000)
    call reserve "${args[@]}" > "$run/reserved.json"
    call inspect "${args[@]}" > "$run/reopened.json"
    cmp "$run/reserved.json" "$run/reopened.json"
    journal="$root/fictional-preview-risk.riskj"
    before="$(sha256sum "$journal")"
    if call consume "$root" "$diagnostic" "$digest" 999 12 47000 > "$run/refused.json" 2> "$run/refused.err"; then
        echo "ERROR: incorrect reviewed budget accepted" >&2
        exit 1
    fi
    test ! -s "$run/refused.json"
    test "$before" = "$(sha256sum "$journal")"
    call consume "${args[@]}" > "$run/consumed.json"
    call inspect "${args[@]}" > "$run/recovered.json"
    cmp "$run/consumed.json" "$run/recovered.json"
    before="$(sha256sum "$journal")"
    if call consume "${args[@]}" > "$run/refused.json" 2> "$run/refused.err"; then
        echo "ERROR: repeated consumption accepted" >&2
        exit 1
    fi
    test ! -s "$run/refused.json"
    test "$before" = "$(sha256sum "$journal")"
    python3 - "$run" "$budget" "$digest" <<'PY'
import json
from pathlib import Path
import sys
root, budget, digest = Path(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
a, b = (json.loads((root / name).read_text()) for name in ("reserved.json", "consumed.json"))
assert a["risk"]["risk_state"] == "Reserved"
assert b["risk"]["risk_state"] == "Consumed"
assert a["risk"]["binding_id"] == b["risk"]["binding_id"]
for receipt in (a, b):
    assert receipt["diagnostic_sha256"] == digest
    assert receipt["authenticated_provenance_verified"] is False
    assert receipt["trading_authorized"] is False
    assert receipt["submission_requests"] == 0
    risk = receipt["risk"]
    assert risk["hold_retained"] is True
    assert risk["plan"]["modeled_budget_cents"] == budget * 100
    assert 0 < risk["reserved_usd_cents"] <= budget * 100
    assert all(risk[k] == 0 for k in ("submission_requests", "ledger_postings", "reservation_releases"))
print(f"budget={budget} reserve_cents={b['risk']['reserved_usd_cents']} diagnostic={digest}")
PY
    sha256sum "$run/consumed.json" "$run/recovered.json"
done
echo "DURABLE FIXTURE PREVIEW AUTHORIZATION PASSED"
echo "No network, authenticated preview, submission, posting or release."
