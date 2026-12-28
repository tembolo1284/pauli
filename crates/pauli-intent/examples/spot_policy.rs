//! Fictional fixtures only. No authentication, private balances or venue IO.
use pauli_intent::budget::OfflineBudget;
use pauli_intent::market::{
    MarketPolicy,
    ioc::Snapshot,
    sell::{InventoryObservation, SellControls, SellPolicy},
    spot_policy::{SpotPlanning, offline_policy_enabled},
};
use pauli_intent::spot_contract::{SpotContract, SpotProduct};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [mode, product_id, kind, amount, bps, bound] = args.as_slice() else {
        return Err("usage: spot_policy --offline PRODUCT passive-buy|ioc-buy|passive-sell|ioc-sell AMOUNT BPS PRICE_BOUND".into());
    };
    if mode != "--offline" || bps.is_empty() || !bps.bytes().all(|b| b.is_ascii_digit()) {
        return Err("explicit offline mode and unsigned basis points required".into());
    }
    let product = SpotProduct::parse(product_id)?;
    if !offline_policy_enabled(product) {
        return Err("product not onboarded for offline spot policies".into());
    }
    let (market, inventory) = match product {
        SpotProduct::Btc => (
            include_str!("../fixtures/btc-ioc.json"),
            include_str!("../fixtures/btc-sell-inventory.json"),
        ),
        SpotProduct::Eth => (
            include_str!("../fixtures/eth-spot-contract.json"),
            include_str!("../fixtures/eth-sell-inventory.json"),
        ),
        _ => return Err("no offline fixture".into()),
    };
    let snapshot: Snapshot = serde_json::from_str(market)?;
    let contract = SpotContract::from_public(product, &snapshot.product)?;
    let planner = SpotPlanning::new(
        &contract,
        &snapshot,
        1200,
        MarketPolicy {
            max_quote_age_ms: 1000,
            max_round_trip_ms: 500,
            max_future_skew_ms: 50,
            max_spread_basis_points: 100,
        },
    )?;
    let plan = match kind.as_str() {
        "passive-buy" => serde_json::to_value(planner.passive_buy(
            OfflineBudget::from_usd(amount)?,
            bps.parse()?,
            bound,
        )?)?,
        "ioc-buy" => serde_json::to_value(planner.ioc_buy(
            OfflineBudget::from_usd(amount)?,
            bps.parse()?,
            bound,
        )?)?,
        "passive-sell" | "ioc-sell" => {
            let inventory: InventoryObservation = serde_json::from_str(inventory)?;
            let order_policy = if kind == "passive-sell" {
                SellPolicy::Passive {
                    offset_bps: bps.parse()?,
                }
            } else {
                SellPolicy::Ioc {
                    slippage_bps: bps.parse()?,
                }
            };
            serde_json::to_value(planner.sell(
                &inventory,
                SellControls {
                    base_size: amount,
                    hard_floor_usd: bound,
                    order_policy,
                },
            )?)?
        }
        _ => return Err("unknown offline spot policy".into()),
    };
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "schema": "pauli.offline-spot-policy-fixture.v1",
            "source": "SyntheticFixture",
            "plan": plan,
        }))?
    );
    Ok(())
}
