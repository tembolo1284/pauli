#!/usr/bin/env bash
# All observations are fictional; no credentials, venue clients or live state.
set -euo pipefail
umask 077
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
export CARGO_NET_OFFLINE=true
RUN="$(mktemp -d)"
trap 'rm -rf -- "$RUN"' EXIT
call() {
    cargo run --quiet --offline --locked --manifest-path integrations/riskrt/Cargo.toml \
        --example ioc_preview_admission -- "$@" 50 2 47000
}
refuse() {
    if call "$@" > "$RUN/refusal.json" 2> "$RUN/refusal.err"; then
        echo "Unexpected acceptance: $*" >&2
        exit 1
    fi
    test ! -s "$RUN/refusal.json"
}
for scenario in full partial zero ambiguous; do
    root="$RUN/$scenario"
    outcome="$scenario"
    if [[ "$scenario" == ambiguous ]]; then outcome=full; fi
    digest="$(call capture "$root" - "$outcome")"
    refuse reserve "$root" wrong "$outcome"
    call reserve "$root" "$digest" "$outcome" > "$RUN/reserve.json"
    case "$scenario" in
        partial)
            refuse report "$root" "$digest" "$outcome"
            call recover "$root" "$digest" "$outcome" > "$RUN/$scenario.json"
            ;;
        ambiguous)
            refuse marker "$root" "$digest" "$outcome"
            ;;
        *)
            call execute "$root" "$digest" "$outcome" > "$RUN/$scenario.json"
            ;;
    esac
    before="$(sha256sum "$root/execution/"* "$root/fixture.riskj")"
    refuse execute "$root" "$digest" "$outcome"
    refuse recover "$root" wrong "$outcome"
    if [[ "$scenario" == ambiguous ]]; then
        refuse recover "$root" "$digest" "$outcome"
        test ! -e "$root/execution/report.json"
        test ! -e "$root/execution/completion.json"
    else
        call recover "$root" "$digest" "$outcome" > "$RUN/recovered.json"
        cmp "$RUN/$scenario.json" "$RUN/recovered.json"
    fi
    test "$before" = "$(sha256sum "$root/execution/"* "$root/fixture.riskj")"
done
python3 - "$RUN" <<'PY'
import json
import sys
from pathlib import Path
root = Path(sys.argv[1])
for scenario, lots in (("full", 105482), ("partial", 52741), ("zero", 0)):
    record = json.loads((root / f"{scenario}.json").read_text())
    report = record["report"]
    admission = report["claim"]["preview_admission"]
    assert admission["diagnostic_sha256"] == json.loads(
        (root / scenario / "diagnostic.json").read_text()
    )["sha256"]
    assert report["settlement"]["filled_lots"] == lots
    assert report["consumed_risk_receipt"]["risk_state"] == "Consumed"
    assert record["terminal_ready"] and record["hold_retained"]
    assert not record["trading_authorized"] and not admission["authenticated_provenance_verified"]
    assert report["synthetic_attempts"] == 1
    assert all(report[k] == 0 for k in ("submission_requests", "ledger_postings", "reservation_releases"))
    print(f"{scenario}: lots={lots}, preview-bound, hold retained")
PY
echo "PREVIEW-BOUND FIXTURE IOC ADMISSION PASSED"
echo "No authenticated previews, actual submissions, postings or releases."
