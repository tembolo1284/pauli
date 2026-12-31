#!/usr/bin/env bash
# Offline only. Every process owns an isolated disposable fixture scope.
set -euo pipefail
umask 077
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
export CARGO_NET_OFFLINE=true
RUN="$(mktemp -d)"
trap 'rm -rf -- "$RUN"' EXIT
binary=$(
    cargo build --quiet --offline --locked --manifest-path integrations/riskrt/Cargo.toml \
        --example eth_preview_admission --message-format=json |
    python3 -c 'import json, sys
paths = [r["executable"] for r in map(json.loads, sys.stdin)
         if r.get("reason") == "compiler-artifact" and r["target"]["name"] == "eth_preview_admission"
         and r.get("executable")]
assert len(paths) == 1
print(paths[0])'
)
test -x "$binary"
call() {
    "$binary" "$@"
}
refuse() {
    if call "$@" > "$RUN/refused.json" 2> "$RUN/refused.err"; then
        echo "Unexpected acceptance: $*" >&2
        exit 1
    fi
    test ! -s "$RUN/refused.json"
}
files_hash() {
    sha256sum "$1/fictional-execution/"* "$1/fictional-eth.riskj" "$1/preview.json"
}
for kind in passive-buy ioc-buy passive-sell ioc-sell; do
    for scenario in full partial zero; do
        label="$kind-$scenario"
        root="$RUN/$label"
        call reserve "$root" "$kind" "$scenario" > /dev/null
        refuse report "$root" "$kind" "$scenario"
        test -f "$root/fictional-execution/report.json"
        test ! -e "$root/fictional-execution/completion.json"
        before_report="$(sha256sum "$root/fictional-execution/report.json" "$root/fictional-eth.riskj")"
        call recover "$root" "$kind" "$scenario" > "$RUN/$label.first.json"
        test "$before_report" = "$(sha256sum "$root/fictional-execution/report.json" "$root/fictional-eth.riskj")"
        before="$(files_hash "$root")"
        refuse execute "$root" "$kind" "$scenario"
        call recover "$root" "$kind" "$scenario" > "$RUN/$label.second.json"
        cmp "$RUN/$label.first.json" "$RUN/$label.second.json"
        test "$before" = "$(files_hash "$root")"
    done
done
for interruption in claimed consumed marker; do
    root="$RUN/$interruption"
    call reserve "$root" ioc-buy full > /dev/null
    refuse "$interruption" "$root" ioc-buy full
    before="$(files_hash "$root")"
    refuse recover "$root" ioc-buy full
    refuse execute "$root" ioc-buy full
    test "$before" = "$(files_hash "$root")"
    test ! -e "$root/fictional-execution/report.json"
    test ! -e "$root/fictional-execution/completion.json"
done
python3 - "$RUN" <<'PY'
from decimal import Decimal as D
from pathlib import Path
import json
import sys

root = Path(sys.argv[1])
lot, tick = D("0.000002"), D("0.05")
for kind, qty, limit, reserve, best in (
    ("passive-buy", 7076, 69945, D(50), 69945),
    ("ioc-buy", 3534, 70024, D(25), 70003),
    ("passive-sell", 2000, 70039, D(0), 70039),
    ("ioc-sell", 2000, 69981, D(0), 70002),
):
    buy, passive = kind.endswith("buy"), kind.startswith("passive")
    for scenario, filled in (("full", qty), ("partial", qty // 2), ("zero", 0)):
        result = json.loads((root / f"{kind}-{scenario}.first.json").read_text())
        report = result["report"]
        s, risk = report["settlement"], report["consumed_risk_receipt"]
        import hashlib
        envelope = json.loads((root / f"{kind}-{scenario}" / "preview.json").read_text())
        review = report["claim"]["preview_admission"]
        canonical = json.dumps(envelope["record"], sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()
        assert hashlib.sha256(canonical).hexdigest() == envelope["sha256"] == review["diagnostic_sha256"]
        assert len(review["risk_inputs_sha256"]) == 64
        assert not review["authenticated_provenance_verified"] and not review["trading_authorized"]
        inv, cash = s["modeled_inventory"], s["modeled_cash"]
        fills = s["fills"]
        expected = {"full": [(best, qty // 2), (limit, qty - qty // 2)],
                    "partial": [(best, qty // 2)], "zero": []}[scenario]
        assert [(f["price_ticks"], f["quantity_lots"]) for f in fills] == expected
        assert len({f["execution_id"] for f in fills}) == len(fills) == s["unique_fills"]
        gross = fees = D(0)
        for f in fills:
            val = D(f["quantity_lots"]) * lot * D(f["price_ticks"]) * tick
            assert D(f["gross_usd"]) == val
            assert D(f["commission_usd"]) == val * D("0.005")
            assert f["price_ticks"] <= limit if buy else f["price_ticks"] >= limit
            gross += val
            fees += D(f["commission_usd"])
        assert s["filled_lots"] == sum(f["quantity_lots"] for f in fills) == filled
        assert s["limit_ticks"] == limit
        assert s["canceled_lots"] + filled == s["requested_lots"] == qty
        assert s["terminal_status"] == ("FILLED" if filled == qty else "CANCELLED")
        assert s["terminal_reason"] == ("filled" if filled == qty else "explicit-fixture-cancellation" if passive else "ioc-remainder")
        assert D(s["gross_usd"]) == gross
        assert D(s["commission_usd"]) == fees <= gross * D("0.01")
        debit, credit = (gross + fees, D(0)) if buy else (D(0), gross - fees)
        assert D(s["debit_usd"]) == D(cash["execution_debit_usd"]) == debit
        assert D(s["credit_usd"]) == D(cash["execution_credit_usd"]) == credit
        assert D(cash["initial_reserved_usd"]) == reserve
        assert D(cash["returned_at_terminal_usd"]) + debit == reserve
        assert D(cash["terminal_hold_usd"]) == 0
        acquired, sold = (D(filled) * lot, D(0)) if buy else (D(0), D(filled) * lot)
        assert D(inv["acquired_base"]) == acquired and D(inv["sold_base"]) == sold
        assert D(inv["initial_settled_base"]) == D("0.020001")
        assert D(inv["initial_available_base"]) == D("0.010001")
        assert D(inv["final_settled_base"]) == D("0.020001") + acquired - sold
        assert D(inv["final_available_base"]) == D("0.010001") + acquired - sold
        assert D(inv["initial_held_base"]) == (D(0) if buy else D(qty) * lot)
        assert D(inv["returned_at_terminal_base"]) + sold == D(inv["initial_held_base"])
        assert D(inv["terminal_hold_base"]) == 0
        assert risk["risk_state"] == "Consumed"
        assert result["actual_reserved_usd_cents"] == reserve * 100
        assert result["actual_reserved_sell_lots"] == (0 if buy else qty)
        assert result["actual_pending_buy_lots"] == (qty if buy else 0)
        assert result["terminal_ready"] and result["hold_retained"]
        assert report["synthetic_attempts"] == 1
        assert not result["trading_authorized"]
        assert all(report[k] == 0 for k in ("submission_requests", "ledger_postings", "reservation_releases"))
        print(f"{kind}/{scenario}: filled={filled} canceled={qty-filled} debit={debit} credit={credit} final_ETH={inv['final_available_base']} retained_hold=true")
PY
echo "PREVIEW-BOUND OFFLINE ETH ADMISSION PASSED"
echo "12 independent exact settlements; 3 ambiguous boundaries refused."
echo "No venue connections, submissions, ledger postings or reservation releases."
