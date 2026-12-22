"""Validate the original timing probe and interactive View-only runs."""

import re


def common(report, client_id, mode):
    if not isinstance(client_id, str) or not client_id:
        raise ValueError("missing client ID")
    expected = {
        "version": 1, "mode": mode, "product_id": "BTC-USD",
        "client_order_id": client_id, "budget_cents": 2500,
        "live_authorization": False, "order_claim_created": False,
        "submission_requests": 0, "cancellation_requests": 0,
    }
    for key, value in expected.items():
        if type(report[key]) is not type(value) or report[key] != value:
            raise ValueError(f"unexpected {key}")
    start, total, left = (report[k] for k in (
        "initial_window_ms", "total_ms", "remaining_ms"
    ))
    if any(type(n) is not int or n < 0 for n in (start, total, left)):
        raise ValueError("invalid timing fields")
    if not 0 < left <= start - total or start > 30_000:
        raise ValueError("inconsistent timing window")


def validate(report, client_id):
    common(report, client_id, "view-only-validation-timing")
    rounds = report["venue_rounds_ms"]
    if type(rounds) is not list or len(rounds) != 3:
        raise ValueError("expected three rounds")
    parts = [report["setup_ms"], *rounds, report["final_admission_ms"]]
    if any(type(n) is not int or n < 0 for n in parts) or sum(parts) != report["total_ms"]:
        raise ValueError("inconsistent probe durations")


def validate_practice(report, client_id):
    common(report, client_id, "view-only-practice")
    probe = report["timing"]
    validate(probe, client_id)
    digest = report["review_digest"]
    if not re.fullmatch("[0-9a-f]{64}", digest) or digest != probe["review_digest"]:
        raise ValueError("probe and practice must use the same draft")
    entry, review = report["input_ms"], report["review_ms"]
    if type(entry) is not int or type(review) is not int or not 0 <= entry <= review:
        raise ValueError("invalid operator timing")
    if (review + probe["total_ms"] > report["total_ms"]
            or probe["initial_window_ms"] > report["initial_window_ms"]
            or report["remaining_ms"] > probe["remaining_ms"]):
        raise ValueError("inconsistent practice window")
