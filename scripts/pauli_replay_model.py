"""Exact normalization of validated Pauli execution exports."""

from dataclasses import dataclass

from pauli_execution_export import (
    MODES,
    atoms,
    check,
    digest,
    identifier,
)


@dataclass(frozen=True)
class ReplayScope:
    mode: str
    portfolio_id: str
    product_id: str

    def __post_init__(self):
        check(
            self.mode in MODES,
            "explicit execution mode required",
        )
        identifier(self.portfolio_id)
        check(
            self.product_id == "BTC-USD",
            "unsupported replay product",
        )

    def require(self, body):
        scope = body["scope"]

        check(
            body["venue"] == "coinbase-spot"
            and scope["mode"] == self.mode
            and scope["portfolio_id"] == self.portfolio_id
            and scope["product_id"] == self.product_id,
            "replay scope mismatch",
        )


def atom_string(value):
    return str(atoms(value))


def normalize_order(body):
    """Project an already validated export; do not infer fee currency."""

    scope = body["scope"]
    totals = body["totals"]

    fills = [
        {
            "execution_id": row["execution_id"],
            "entry_id": row["entry_id"],
            "trade_id": row["trade_id"],
            "trade_time": row["trade_time"],
            "base_atoms": atom_string(row["base_size"]),
            "price_atoms": atom_string(row["price"]),
            "gross_quote_atoms": atom_string(row["gross_quote"]),
            "commission_reported_atoms": atom_string(
                row["commission_reported"]
            ),
            "commission_currency": row["commission_currency"],
        }
        for row in body["executions"]
    ]

    return {
        "export_id": body["export_id"],
        "export_body_sha256": digest(body),
        "client_order_id": scope["client_order_id"],
        "venue_order_id": scope["venue_order_id"],
        "terminal_status": body["terminal_status"],
        "side": body["side"],
        "base_asset": body["base_asset"],
        "quote_asset": body["quote_asset"],
        "requested_base_atoms": atom_string(
            body["requested_base"]
        ),
        "filled_base_atoms": atom_string(
            totals["filled_base"]
        ),
        "unfilled_base_atoms": str(
            atoms(body["requested_base"])
            - atoms(totals["filled_base"])
        ),
        "limit_price_atoms": atom_string(
            body["limit_price"]
        ),
        "base_increment_atoms": atom_string(
            body["base_increment"]
        ),
        "price_increment_atoms": atom_string(
            body["price_increment"]
        ),
        "gross_quote_atoms": atom_string(
            totals["gross_quote"]
        ),
        "commission_reported_atoms": atom_string(
            totals["commission_reported"]
        ),
        "source": {
            key: body[key]
            for key in (
                "plan_digest",
                "claim_sha256",
                "completion_sha256",
                "evidence_file_sha256",
                "identity_recovered",
            )
        },
        "executions": fills,
    }
