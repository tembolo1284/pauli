//! Configurable passive buy planning on a compiled-in fictional snapshot.
//! This example never reads credentials, contacts an exchange, or emits
//! an approval or submission payload.

use pauli_intent::budget::OfflineBudget;
use pauli_intent::market::{MarketPolicy, passive::PassiveSnapshot};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [
        mode,
        budget_flag,
        budget,
        offset_flag,
        offset,
        ceiling_flag,
        ceiling,
    ] = args.as_slice()
    else {
        return Err(
            "expected --offline --budget-usd USD --offset-bps BPS --ceiling-usd USD".into(),
        );
    };
    if mode != "--offline"
        || budget_flag != "--budget-usd"
        || offset_flag != "--offset-bps"
        || ceiling_flag != "--ceiling-usd"
        || offset.is_empty()
        || !offset.bytes().all(|b| b.is_ascii_digit())
    {
        return Err("explicit offline mode and exact budget/offset/ceiling flags required".into());
    }
    let snapshot: PassiveSnapshot = serde_json::from_str(include_str!("../fixtures/btc-ioc.json"))?;
    let plan = snapshot.plan_buy(
        1200,
        MarketPolicy {
            max_quote_age_ms: 1000,
            max_round_trip_ms: 500,
            max_future_skew_ms: 100,
            max_spread_basis_points: 10,
        },
        OfflineBudget::from_usd(budget)?,
        offset.parse()?,
        ceiling,
    )?;
    println!("{}", serde_json::to_string_pretty(&plan)?);
    Ok(())
}
