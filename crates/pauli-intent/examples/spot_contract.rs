use pauli_intent::market::{MarketPolicy, ioc::Snapshot};
use pauli_intent::spot_contract::{SpotContract, SpotProduct};
use serde_json::json;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [mode, product] = args.as_slice() else {
        return Err("usage: spot_contract --offline BTC-USD|ETH-USD".into());
    };
    if mode != "--offline" {
        return Err("offline fixture mode only".into());
    }
    let expected = SpotProduct::parse(product)?;
    let fixture = match expected {
        SpotProduct::Btc => include_str!("../fixtures/btc-ioc.json"),
        SpotProduct::Eth => include_str!("../fixtures/eth-spot-contract.json"),
        _ => return Err("product not onboarded for offline contract".into()),
    };
    let snapshot: Snapshot = serde_json::from_str(fixture)?;
    let contract = SpotContract::from_public(expected, &snapshot.product)?;
    let units = contract.book_units(
        &snapshot.book,
        1200,
        MarketPolicy {
            max_quote_age_ms: 1000,
            max_round_trip_ms: 500,
            max_future_skew_ms: 50,
            max_spread_basis_points: 100,
        },
    )?;
    let spec = contract.instrument();
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "schema": "pauli.offline-spot-contract.v1",
            "mode": "SyntheticFixture",
            "product_id": contract.product().product_id(),
            "instrument_id": spec.id().as_str(),
            "base_increment": spec.quantity_increment().format_count(1),
            "price_increment": spec.price_increment().format_count(1),
            "minimum_quantity_lots": spec.minimum_quantity().lots(),
            "minimum_quote_usd": contract.minimum_quote().to_string(),
            "bid_ticks": units.bid_ticks,
            "ask_ticks": units.ask_ticks,
            "bid_lots": units.bid_lots,
            "ask_lots": units.ask_lots,
            "ioc_public_flags_compatible": contract.ioc_compatible(),
            "venue_preview_verified": false,
            "risk_approved": false,
            "reservation_created": false,
            "trading_authorized": false,
            "submission_requests": 0
        }))?
    );
    Ok(())
}
