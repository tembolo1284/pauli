#!/usr/bin/env bash
# Real offline completion verification, fictional balances only.
set -euo pipefail
umask 077

cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
export CARGO_NET_OFFLINE=true
export PYTHONDONTWRITEBYTECODE=1

RUN="$(mktemp -d)"
trap 'rm -rf -- "$RUN"' EXIT

cargo run --offline --locked --quiet     -p pauli-submit --example pilot_drill --     --offline "$RUN/states" > "$RUN/drill.json"

STATE="$RUN/states/complete"
shopt -s nullglob
claims=("$STATE/claims/"*.attempt.json)
[[ ${#claims[@]} -eq 1 ]]
ATTEMPT="${claims[0]}"
LOCKS="$STATE/locks"
PORTFOLIO="$(python3 scripts/pauli_accounting_fixture.py "$ATTEMPT" "$RUN/wallet")"

cargo run --offline --locked --quiet     -p pauli-submit --example execution_export --     export "$ATTEMPT" "$LOCKS" "$RUN/export.json"

python3 scripts/replay_execution_exports.py build     --mode OfflineOnly --portfolio-id "$PORTFOLIO" --product-id BTC-USD     --receipt "$RUN/replay.json" "$RUN/export.json"

ARGS=(
    --mode OfflineOnly --portfolio-id "$PORTFOLIO"
    --attempt "$ATTEMPT" --locks "$LOCKS"
    --before "$RUN/wallet/before.json" --after "$RUN/wallet/after.json"
    --export "$RUN/export.json" --replay "$RUN/replay.json"
)

for n in 1 2; do
    python3 scripts/coinbase_accounting_evidence.py build         "${ARGS[@]}" --candidate "$RUN/candidate-$n.json"
done

cmp "$RUN/candidate-1.json" "$RUN/candidate-2.json"

python3 scripts/coinbase_accounting_evidence.py verify     "${ARGS[@]}" --candidate "$RUN/candidate-1.json"

python3 - "$RUN/candidate-1.json" <<'PY'
import json
import sys
from pathlib import Path

body = json.loads(Path(sys.argv[1]).read_text())["body"]
c = body["comparison"]
assert c["observed_usd_delta_atoms"] == "-12377950000000000000"
assert c["observed_btc_delta_atoms"] == "10000000000000000"
assert c["gross_quote_atoms"] == "12374950000000000000"
assert c["commission_reported_atoms"] == "3000000000000000"
assert c["commission_currency"] is None
assert c["matched_under_hypothesis"] is True
assert all(body[k] is False for k in (
    "source_provenance_verified", "account_mapping_verified",
    "fee_denomination_verified", "wallet_reconciled", "posting_authorized",
    "accounting_posted", "reservation_released", "trading_authorized",
))
print(json.dumps(c, indent=2, sort_keys=True))
PY

sha256sum "$RUN/candidate-1.json" "$RUN/candidate-2.json"
echo "OFFLINE ACCOUNTING EVIDENCE PASSED"
echo "No venue connections, accounting postings, reservation releases or trading authority."
