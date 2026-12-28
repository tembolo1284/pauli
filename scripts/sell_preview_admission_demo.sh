#!/usr/bin/env bash
# Fictional observations only; no venue clients, credentials or live state.
set -euo pipefail
umask 077
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
export CARGO_NET_OFFLINE=true
RUN="$(mktemp -d)"
trap 'rm -rf -- "$RUN"' EXIT
call() {
    cargo run --quiet --offline --locked --manifest-path integrations/riskrt/Cargo.toml \
        --example sell_preview_admission -- "$@" 0.001 2 46000
}
refuse() {
    if call "$@" > "$RUN/refusal.json" 2> "$RUN/refusal.err"; then
        echo "Unexpected acceptance: $*" >&2
        exit 1
    fi
    test ! -s "$RUN/refusal.json"
}
for kind in passive ioc; do
    for scenario in full partial zero; do
        label="$kind-$scenario"
        root="$RUN/$label"
        digest="$(call capture "$root" - "$scenario" "$kind")"
        refuse reserve "$root" wrong "$scenario" "$kind"
        call reserve "$root" "$digest" "$scenario" "$kind" > "$RUN/$label.reserved.json"
        if [[ "$scenario" == partial ]]; then
            refuse report "$root" "$digest" "$scenario" "$kind"
            test ! -e "$root/execution/completion.json"
            call recover "$root" "$digest" "$scenario" "$kind" > "$RUN/$label.json"
        else
            call execute "$root" "$digest" "$scenario" "$kind" > "$RUN/$label.json"
        fi
        before="$(sha256sum "$root/diagnostic.json" "$root/execution/"* "$root/fixture.riskj")"
        refuse execute "$root" "$digest" "$scenario" "$kind"
        refuse recover "$root" wrong "$scenario" "$kind"
        call recover "$root" "$digest" "$scenario" "$kind" > "$RUN/recovered.json"
        cmp "$RUN/$label.json" "$RUN/recovered.json"
        test "$before" = "$(sha256sum "$root/diagnostic.json" "$root/execution/"* "$root/fixture.riskj")"
    done
done
for stop in consumed marker; do
    root="$RUN/$stop"
    digest="$(call capture "$root" - full ioc)"
    call reserve "$root" "$digest" full ioc > /dev/null
    refuse "$stop" "$root" "$digest" full ioc
    before="$(sha256sum "$root/execution/"* "$root/fixture.riskj")"
    refuse recover "$root" "$digest" full ioc
    refuse execute "$root" "$digest" full ioc
    test ! -e "$root/execution/report.json"
    test ! -e "$root/execution/completion.json"
    test "$before" = "$(sha256sum "$root/execution/"* "$root/fixture.riskj")"
done
python3 - "$RUN" <<'PY'
import json
import sys
from pathlib import Path
from decimal import Decimal as D
root = Path(sys.argv[1])
for kind in ("passive", "ioc"):
    for scenario, lots in (("full", 100000), ("partial", 50000), ("zero", 0)):
        label = f"{kind}-{scenario}"
        record = json.loads((root / f"{label}.json").read_text())
        reserved = json.loads((root / f"{label}.reserved.json").read_text())
        report = record["report"]
        admission = report["claim"]["preview_admission"]
        s = report["settlement"]
        assert admission["diagnostic_sha256"] == json.loads(
            (root / label / "diagnostic.json").read_text()
        )["sha256"] == reserved["diagnostic_sha256"]
        assert admission["risk_inputs_sha256"] == reserved["risk_inputs_sha256"]
        assert s["filled_lots"] == lots
        assert s["canceled_lots"] == 100000 - lots
        assert D(s["gross_usd"]) - D(s["commission_usd"]) == D(s["net_usd"])
        assert report["consumed_risk_receipt"]["risk_state"] == "Consumed"
        assert record["terminal_ready"] and record["hold_retained"]
        assert record["actual_reserved_sell_lots"] == 100000
        assert not record["trading_authorized"] and not admission["authenticated_provenance_verified"]
        assert report["synthetic_attempts"] == 1
        assert all(report[k] == 0 for k in ("submission_requests", "ledger_postings", "reservation_releases"))
        print(f"{kind}/{scenario}: filled={lots} net={s['net_usd']} preview-bound; hold retained")
PY
echo "PREVIEW-BOUND FIXTURE SELL ADMISSION PASSED"
echo "No authenticated previews, actual submissions, postings or releases."
