//! Offline-only deterministic fixture; never contacts a venue.
use pauli_intent::market::{
    MarketPolicy,
    ioc::Snapshot,
    sell::{InventoryObservation, SellControls, SellPolicy},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [mode, kind, size, bps, floor] = args.as_slice() else {
        return Err("expected --offline passive|ioc BASE_SIZE DISTANCE_BPS FLOOR_USD".into());
    };
    if mode != "--offline" || bps.is_empty() || !bps.bytes().all(|b| b.is_ascii_digit()) {
        return Err("explicit offline mode and unsigned basis points required".into());
    }
    let order_policy = match kind.as_str() {
        "passive" => SellPolicy::Passive {
            offset_bps: bps.parse()?,
        },
        "ioc" => SellPolicy::Ioc {
            slippage_bps: bps.parse()?,
        },
        _ => return Err("unknown offline sell policy".into()),
    };
    let s: Snapshot = serde_json::from_str(include_str!("../fixtures/btc-ioc.json"))?;
    let inventory: InventoryObservation =
        serde_json::from_str(include_str!("../fixtures/btc-sell-inventory.json"))?;
    let plan = s.plan_sell(
        &inventory,
        1200,
        MarketPolicy {
            max_quote_age_ms: 1000,
            max_round_trip_ms: 500,
            max_future_skew_ms: 100,
            max_spread_basis_points: 10,
        },
        SellControls {
            base_size: size,
            hard_floor_usd: floor,
            order_policy,
        },
    )?;
    println!("{}", serde_json::to_string_pretty(&plan)?);
    Ok(())
}
