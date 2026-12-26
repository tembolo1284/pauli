#!/usr/bin/env bash
# No venue connections; isolated temporary fixture journals.
set -euo pipefail
umask 077
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
export CARGO_NET_OFFLINE=true
RUN="$(mktemp -d)"
trap 'rm -rf -- "$RUN"' EXIT
call() {
    cargo run --quiet --offline --locked --manifest-path integrations/riskrt/Cargo.toml \
        --example ioc_simulation -- "$@" 50 2 47000
}
refuse() {
    if call "$@" > "$RUN/refused.json" 2> "$RUN/refused.err"; then
        echo "Unexpected acceptance: $*" >&2
        exit 1
    fi
    test ! -s "$RUN/refused.json"
}
for scenario in full partial zero; do
    root="$RUN/$scenario"
    call reserve "$root" "$scenario" > /dev/null
    if [[ "$scenario" == partial ]]; then
        refuse report "$root" "$scenario"
        test -f "$root/fictional-execution/report.json"
        test ! -e "$root/fictional-execution/completion.json"
        call recover "$root" "$scenario" > "$RUN/$scenario.first.json"
    else
        call execute "$root" "$scenario" > "$RUN/$scenario.first.json"
    fi
    before="$(sha256sum "$root/fictional-execution/"* "$root/fictional-ioc-simulation.riskj")"
    refuse execute "$root" "$scenario"
    call recover "$root" "$scenario" > "$RUN/$scenario.second.json"
    cmp "$RUN/$scenario.first.json" "$RUN/$scenario.second.json"
    test "$before" = "$(sha256sum "$root/fictional-execution/"* "$root/fictional-ioc-simulation.riskj")"
done
root="$RUN/ambiguous"
call reserve "$root" full > /dev/null
refuse marker "$root" full
before="$(sha256sum "$root/fictional-execution/"* "$root/fictional-ioc-simulation.riskj")"
refuse recover "$root" full
refuse execute "$root" full
test "$before" = "$(sha256sum "$root/fictional-execution/"* "$root/fictional-ioc-simulation.riskj")"
test ! -e "$root/fictional-execution/report.json"
test ! -e "$root/fictional-execution/completion.json"
python3 - "$RUN" <<'PY'
import json
import sys
from decimal import Decimal
from pathlib import Path

root = Path(sys.argv[1])
for scenario, lots in (("full", 105482), ("partial", 52741), ("zero", 0)):
    result = json.loads((root / f"{scenario}.first.json").read_text())
    report = result["report"]
    s = report["settlement"]
    assert s["filled_lots"] == lots
    assert s["canceled_lots"] + lots == s["requested_lots"] == 105482
    assert s["terminal_status"] == ("FILLED" if scenario == "full" else "CANCELLED")
    assert Decimal(s["gross_usd"]) + Decimal(s["commission_usd"]) == Decimal(s["debit_usd"])
    assert Decimal(s["debit_usd"]) <= 50
    assert report["synthetic_attempts"] == 1
    assert report["consumed_risk_receipt"]["risk_state"] == "Consumed"
    assert result["terminal_ready"] and result["hold_retained"]
    assert not result["trading_authorized"]
    assert all(report[k] == 0 for k in ("submission_requests", "ledger_postings", "reservation_releases"))
    print(f"{scenario}: filled={lots} canceled={s['canceled_lots']} debit={s['debit_usd']} hold_retained=true")
PY
echo "DURABLE OFFLINE IOC SIMULATION PASSED"
echo "No venue connections, real submissions, postings or releases."
