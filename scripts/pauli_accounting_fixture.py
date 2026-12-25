"""Fictional pilot-drill wallet evidence; never a live observation."""

import json
import sys
from pathlib import Path

from pauli_execution_export import check
from pilot_wallet_store import save


def make(attempt, output):
    plan = json.loads(Path(attempt).read_text())["approved_plan"]["plan"]
    payload = plan["evidence_record"]["order_payload"]
    check(
        plan["mode"] == "OfflineOnly"
        and payload["client_order_id"] == "demo-client-1"
        and payload["product_id"] == "BTC-USD",
        "only the fictional budgeted pilot drill is supported",
    )
    key = {
        "source": "fixture", "portfolio": payload["retail_portfolio_id"],
        "client": "demo-client-1", "product": "BTC-USD", "cap_cents": 2500,
        "preview_sha256": plan["evidence_sha256"], "preview_ms": 1000,
    }

    def snapshot(phase, start, usd, btc):
        return {
            "binding": key, "phase": phase, "start_ms": start, "end_ms": start + 10,
            "usd": {"account_hash": "a" * 64, "available": usd, "held": "0"},
            "btc": {"account_hash": "b" * 64, "available": btc, "held": "0"},
        }

    output = Path(output)
    output.mkdir(mode=0o700)
    first, last = output / "before.json", output / "after.json"
    save(first, snapshot("before", 1100, "50", "0"))
    save(last, snapshot("after", 201000, "37.62205", "0.01"))
    return key["portfolio"], first, last


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit("expected fictional ATTEMPT and NEW_DIRECTORY")
    print(make(*sys.argv[1:])[0])
