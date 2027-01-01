//! Deterministic USD market-buy forecast using fictional spot books and cash only.
use pauli_intent::context::PreflightContext;
use pauli_intent::market::{
    MarketPolicy,
    ioc::Snapshot,
    spot_policy::{
        SpotPlanning,
        market_buy::{MarketBuy, QuoteRules, check_funding},
    },
};
use pauli_intent::spot_contract::{SpotContract, SpotProduct as P};
use serde_json::json;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if !std::env::args().skip(1).eq(["--offline"]) {
        return Err("expected --offline".into());
    }
    let mut plans = Vec::new();
    let policy = MarketPolicy {
        max_quote_age_ms: 1000,
        max_round_trip_ms: 500,
        max_future_skew_ms: 50,
        max_spread_basis_points: 100,
    };
    for (product, usd, book) in [
        (P::Btc, "40.00", include_str!("../fixtures/btc-ioc.json")),
        (
            P::Eth,
            "50.00",
            include_str!("../fixtures/eth-spot-contract.json"),
        ),
    ] {
        let s: Snapshot = serde_json::from_str(book)?;
        let c = SpotContract::from_public(product, &s.product)?;
        let q = QuoteRules {
            product,
            quote_increment: "0.01",
            quote_max_size: "1000",
            view_only: false,
            auction_mode: false,
        };
        plans.push(SpotPlanning::new(&c, &s, 1200, policy)?.market_buy(usd, q)?);
    }
    let mut ctx: PreflightContext =
        serde_json::from_str(include_str!("../fixtures/preflight.json"))?;
    ctx.balances[0].available = "90.90".into();
    let total = check_funding(&plans, &ctx.binding.portfolio_id, &ctx.balances)?;
    let buys: Vec<_> = plans
        .iter()
        .map(|p: &MarketBuy| {
            json!({
                "product_id": p.product().product_id(), "principal_cents":p.principal_cents(),
                "fee_buffer_cents":p.modeled_fee_cents(), "debit_cents":p.modeled_debit_cents()
            })
        })
        .collect();
    println!(
        "{}",
        json!({
            "schema":"pauli.offline-market-buys.v1", "source":"SyntheticFixture",
            "mode":"OfflineOnly", "currency":"USD", "buys":buys, "required_cents":total,
            "fee_semantics_verified":false, "venue_preview_verified":false,
            "risk_approved":false, "reservation_created":false, "trading_authorized":false,
            "submission_requests":0
        })
    );
    Ok(())
}
