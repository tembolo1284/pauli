//! Fictional offline planning only; no credentials or network access.

use pauli_intent::budget::OfflineBudget;
use pauli_intent::market::{MarketPolicy, ioc::Snapshot};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [
        mode,
        budget_flag,
        budget,
        slippage_flag,
        slippage,
        ceiling_flag,
        ceiling,
    ] = args.as_slice()
    else {
        return Err(
            "expected --offline --budget-usd USD --slippage-bps BPS --ceiling-usd USD".into(),
        );
    };
    if mode != "--offline"
        || budget_flag != "--budget-usd"
        || slippage_flag != "--slippage-bps"
        || ceiling_flag != "--ceiling-usd"
        || slippage.is_empty()
        || !slippage.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(
            "explicit offline mode and exact budget/slippage/ceiling flags required".into(),
        );
    }
    let snapshot: Snapshot = serde_json::from_str(include_str!("../fixtures/btc-ioc.json"))?;
    let plan = snapshot.plan_offline(
        1200,
        MarketPolicy {
            max_quote_age_ms: 1000,
            max_round_trip_ms: 500,
            max_future_skew_ms: 100,
            max_spread_basis_points: 10,
        },
        OfflineBudget::from_usd(budget)?,
        slippage.parse()?,
        ceiling,
    )?;
    println!("{}", serde_json::to_string_pretty(&plan)?);
    Ok(())
}
