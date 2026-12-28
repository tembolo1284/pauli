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
        --example sell_simulation -- "$@" 0.001 2 46000
}
refuse() {
    if call "$@" > "$RUN/refused.json" 2> "$RUN/refused.err"; then
        echo "Unexpected acceptance: $*" >&2
        exit 1
    fi
    test ! -s "$RUN/refused.json"
}
for kind in passive ioc; do
    for scenario in full partial zero; do
        label="$kind-$scenario"
        root="$RUN/$label"
        call reserve "$root" "$scenario" "$kind" > /dev/null
        if [[ "$scenario" == partial ]]; then
            refuse report "$root" "$scenario" "$kind"
            test -f "$root/fictional-execution/report.json"
            test ! -e "$root/fictional-execution/completion.json"
            call recover "$root" "$scenario" "$kind" > "$RUN/$label.first.json"
        else
            call execute "$root" "$scenario" "$kind" > "$RUN/$label.first.json"
        fi
        before="$(sha256sum "$root/fictional-execution/"* "$root/fictional-sell-simulation.riskj")"
        refuse execute "$root" "$scenario" "$kind"
        call recover "$root" "$scenario" "$kind" > "$RUN/$label.second.json"
        cmp "$RUN/$label.first.json" "$RUN/$label.second.json"
        test "$before" = "$(sha256sum "$root/fictional-execution/"* "$root/fictional-sell-simulation.riskj")"
    done
done
for interruption in consumed marker; do
    root="$RUN/$interruption"
    call reserve "$root" full ioc > /dev/null
    refuse "$interruption" "$root" full ioc
    before="$(sha256sum "$root/fictional-execution/"* "$root/fictional-sell-simulation.riskj")"
    refuse recover "$root" full ioc
    refuse execute "$root" full ioc
    test "$before" = "$(sha256sum "$root/fictional-execution/"* "$root/fictional-sell-simulation.riskj")"
    test ! -e "$root/fictional-execution/report.json"
    test ! -e "$root/fictional-execution/completion.json"
done
python3 - "$RUN" <<'PY'
import json
import sys
from decimal import Decimal as D
from pathlib import Path

root = Path(sys.argv[1])
for kind in ("passive", "ioc"):
    for scenario, lots in (("full", 100000), ("partial", 50000), ("zero", 0)):
        result = json.loads((root / f"{kind}-{scenario}.first.json").read_text())
        report = result["report"]
        s = report["settlement"]
        i = s["modeled_inventory"]
        sold = D(lots) / 100000000
        assert s["filled_lots"] == lots
        assert s["canceled_lots"] + lots == s["requested_lots"] == 100000
        assert s["terminal_status"] == ("FILLED" if scenario == "full" else "CANCELLED")
        assert D(s["gross_usd"]) - D(s["commission_usd"]) == D(s["net_usd"]) == D(s["modeled_cash_credit_usd"])
        assert D(i["final_settled_base"]) == D(i["initial_settled_base"]) - sold
        assert D(i["final_available_base"]) == D(i["initial_available_base"]) - sold
        assert D(i["initial_held_base"]) == sold + D(i["canceled_base_returned_at_terminal"])
        assert D(i["terminal_hold_base"]) == 0
        assert report["synthetic_attempts"] == 1
        assert report["consumed_risk_receipt"]["risk_state"] == "Consumed"
        assert result["terminal_ready"] and result["hold_retained"]
        assert result["actual_reserved_sell_lots"] == 100000
        assert not result["trading_authorized"]
        assert all(report[k] == 0 for k in ("submission_requests", "ledger_postings", "reservation_releases"))
        print(f"{kind}/{scenario}: filled={lots} canceled={s['canceled_lots']} net={s['net_usd']} BTC={i['final_available_base']} hold_retained=true")
PY
echo "DURABLE OFFLINE SELL SIMULATION PASSED"
echo "No venue connections, real submissions, postings or releases."
