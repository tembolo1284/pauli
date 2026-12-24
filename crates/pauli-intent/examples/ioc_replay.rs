use pauli_intent::budget::{FEE_BUFFER_BPS, PilotBudget};
use pauli_intent::market::{MarketPolicy, ioc::Snapshot};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let data: Snapshot = serde_json::from_str(include_str!("../fixtures/btc-ioc.json"))?;

    let policy = MarketPolicy {
        max_quote_age_ms: 1000,
        max_round_trip_ms: 500,
        max_future_skew_ms: 100,
        max_spread_basis_points: 10,
    };

    let plan = data.plan(1200, policy, PilotBudget::from_usd("25")?, 2, "46930")?;

    let sizing = plan.sizing();

    println!("OFFLINE BTC-USD BUY LIMIT IOC");

    println!("ask={} limit={}", data.book.ask_price, plan.limit_price());

    println!(
        "lots={} reserve_cents={} fee_buffer_bps={FEE_BUFFER_BPS}",
        sizing.quantity.lots(),
        sizing.reserved_cents
    );

    let cases: &[(&str, &[(&str, u64)])] = &[
        ("full", &[("46918", 10000), ("46920", 50000)]),
        ("partial", &[("46918", 10000), ("46927.39", 50000)]),
        ("moved", &[("46927.39", 60000)]),
    ];

    for (name, asks) in cases {
        let r = plan.replay(asks)?;

        println!(
            "{name} filled={} canceled={} gross_usd={}",
            r.filled_lots, r.canceled_lots, r.gross_usd
        );
    }

    Ok(())
}
