"""One reconstructed execution and its wallet comparison; no posting authority."""

import hashlib
import json

from pauli_execution_export import (
    MAX_BYTES, atoms, canonical, check, checksum, digest, fields, unique_object, validate,
)
from pauli_replay_model import normalize_order
from pauli_replay_receipt import MAX_RECEIPT_BYTES, SCHEMA

AUTHORITY = {
    key: False
    for key in (
        "source_provenance_verified", "account_mapping_verified",
        "fee_denomination_verified", "wallet_reconciled", "accounting_posted",
        "reservation_released", "trading_authorized",
    )
}
MAX_I128 = 2**127 - 1


def sha(data):
    return hashlib.sha256(data).hexdigest()


def parse(data, limit):
    check(len(data) <= limit, "evidence exceeds size limit")

    def reject_constant(_):
        raise ValueError("nonfinite JSON")

    return json.loads(
        data, object_pairs_hook=unique_object, parse_constant=reject_constant,
    )


def integer(value):
    check(type(value) is int and 0 <= value <= 2**64 - 1, "invalid observation integer")
    return value


def balance(value):
    fields(value, {"account_hash", "available", "held"})
    checksum(value["account_hash"])
    available, held = atoms(value["available"]), atoms(value["held"])
    check(held == 0 and available <= MAX_I128, "wallet holds or amount overflow")
    return available


def signed_atoms(text):
    check(isinstance(text, str), "invalid wallet delta")
    return -atoms(text[1:]) if text.startswith("-") else atoms(text)


def observation(value, phase, scope, order):
    fields(value, {"body", "body_sha256", "file_sha256"})
    checksum(value["file_sha256"])
    b = value["body"]
    check(digest(b) == value["body_sha256"], "wallet body checksum")
    fields(b, {"binding", "phase", "start_ms", "end_ms", "usd", "btc"})
    key = b["binding"]
    fields(key, {
        "source", "portfolio", "client", "product", "cap_cents",
        "preview_sha256", "preview_ms",
    })
    check(
        b["phase"] == phase
        and key["source"] == ("fixture" if scope.mode == "OfflineOnly" else "view-only")
        and key["portfolio"] == scope.portfolio_id
        and key["client"] == order["client_order_id"]
        and key["product"] == scope.product_id
        and integer(key["cap_cents"]) == 2500,
        "wallet scope or cap mismatch",
    )
    checksum(key["preview_sha256"])
    preview_ms = integer(key["preview_ms"])
    start, end = integer(b["start_ms"]), integer(b["end_ms"])
    check(0 < start <= end and end - start <= 15000, "wallet observation duration")
    check(start >= preview_ms, "wallet observation predates preview")
    usd, btc = balance(b["usd"]), balance(b["btc"])
    check(b["usd"]["account_hash"] != b["btc"]["account_hash"], "ambiguous wallet accounts")
    return b, usd, btc


def matching_report(report, body, filled, gross, fee, usd_delta, btc_delta):
    fields(report, {
        "version", "mode", "plan_digest", "client_order_id", "venue_order_id",
        "completion_sha256", "venue_status", "fills", "wallet",
        "trading_authorized", "submission_requests", "cancellation_requests",
    })
    scope = body["scope"]
    checksum(report["completion_sha256"])
    check(
        integer(report["version"]) == 1
        and report["mode"] == scope["mode"]
        and report["plan_digest"] == body["plan_digest"]
        and report["client_order_id"] == scope["client_order_id"]
        and report["venue_order_id"] == scope["venue_order_id"]
        and report["venue_status"] == body["terminal_status"]
        and integer(report["fills"]) == len(body["executions"])
        and report["trading_authorized"] is False
        and integer(report["submission_requests"]) == 0
        and integer(report["cancellation_requests"]) == 0,
        "wallet report execution identity",
    )
    w = report["wallet"]
    fields(w, {
        "status", "usd", "btc", "holds_present", "within_cap",
        "debit_with_fees", "commission", "gross_value",
    })
    check(
        w["status"] == "matched"
        and w["holds_present"] is False
        and w["within_cap"] is True
        and atoms(w["gross_value"]) == gross
        and atoms(w["commission"]) == fee
        and atoms(w["debit_with_fees"]) == gross + fee,
        "wallet report requires review",
    )
    for key, delta, expected in (
        ("usd", usd_delta, -(gross + fee)), ("btc", btc_delta, filled),
    ):
        row = w[key]
        fields(row, {"expected", "observed", "unexplained", "matches"})
        check(
            row["matches"] is True
            and signed_atoms(row["observed"]) == delta
            and signed_atoms(row["expected"]) == expected
            and signed_atoms(row["unexplained"]) == 0
            and delta == expected,
            "wallet movement mismatch",
        )


def build(scope, export_data, replay_data, source_data):
    """Source data is locally reconstructed Rust output, never a venue signature."""
    envelope = parse(export_data, MAX_BYTES)
    body = validate(envelope, scope.mode)
    scope.require(body)
    source = parse(source_data, MAX_RECEIPT_BYTES)
    fields(source, {"schema", "export", "observations", "wallet_report"})
    check(source["schema"] == "pauli.accounting-source.v1", "source schema")
    check(canonical(source["export"]) == canonical(envelope), "source and export differ")

    order = normalize_order(body)
    filled = int(order["filled_base_atoms"])
    gross = int(order["gross_quote_atoms"])
    fee = int(order["commission_reported_atoms"])
    check(gross + fee <= 25 * 10**18, "wallet comparison exceeds approved pilot cap")

    # The candidate is tied to one canonical Batch 1 receipt for one export.
    # The independent reconstruction also refuses extra orders and authority.
    replay_body = {
        "scope": {
            "mode": scope.mode, "venue": "coinbase-spot",
            "portfolio_id": scope.portfolio_id, "product_id": scope.product_id,
        },
        "amount_scale": 18,
        "orders": [order],
        "totals": {
            "order_count": 1, "execution_count": len(order["executions"]),
            "filled_base_atoms": str(filled), "gross_quote_atoms": str(gross),
        },
        **AUTHORITY,
    }
    replay_hash = digest(replay_body)
    expected = {
        "schema": SCHEMA, "body_sha256": replay_hash, "body": replay_body,
    }
    check(
        len(replay_data) <= MAX_RECEIPT_BYTES
        and len(order["executions"]) <= 10_000
        and replay_data == canonical(expected) + b"\n",
        "single-order replay receipt mismatch",
    )

    obs = source["observations"]
    fields(obs, {"before", "after"})
    before, usd0, btc0 = observation(obs["before"], "before", scope, order)
    after, usd1, btc1 = observation(obs["after"], "after", scope, order)
    check(
        before["binding"] == after["binding"]
        and before["end_ms"] < after["start_ms"]
        and all(before[k]["account_hash"] == after[k]["account_hash"] for k in ("usd", "btc")),
        "wallet pair mismatch",
    )
    usd_delta, btc_delta = usd1 - usd0, btc1 - btc0
    matching_report(source["wallet_report"], body, filled, gross, fee, usd_delta, btc_delta)

    candidate = {
        "candidate_id": digest(["pauli-accounting-candidate-v1", order["export_id"]]),
        "scope": replay_body["scope"],
        "amount_scale": 18,
        "order": order,
        "export_file_sha256": sha(export_data),
        "replay_body_sha256": replay_hash,
        "replay_file_sha256": sha(replay_data),
        "observations": obs,
        "wallet_report": source["wallet_report"],
        "comparison": {
            "usd_account_hash": before["usd"]["account_hash"],
            "btc_account_hash": before["btc"]["account_hash"],
            "opening_usd_atoms": str(usd0), "closing_usd_atoms": str(usd1),
            "opening_btc_atoms": str(btc0), "closing_btc_atoms": str(btc1),
            "observed_usd_delta_atoms": str(usd_delta),
            "observed_btc_delta_atoms": str(btc_delta),
            "gross_quote_atoms": str(gross), "commission_reported_atoms": str(fee),
            "fee_currency_hypothesis": "USD",
            "commission_currency": None,
            "matched_under_hypothesis": True,
        },
        "local_reconstruction_reported": True,
        "posting_authorized": False,
        **AUTHORITY,
    }
    result = canonical({
        "schema": "pauli.accounting-candidate.v1",
        "body_sha256": digest(candidate), "body": candidate,
    }) + b"\n"
    check(len(result) <= MAX_RECEIPT_BYTES, "accounting candidate too large")
    return result
