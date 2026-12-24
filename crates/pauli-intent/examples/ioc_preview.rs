//! Offline by explicit flag. Only --view-only can contact Coinbase.

#[path = "ioc_preview/checks.rs"]
mod checks;

#[cfg(test)]
#[path = "ioc_preview/tests.rs"]
mod tests;

use pauli_coinbase::PublicClient;
use pauli_coinbase::authenticated::{ReadOnlyClient, ioc::IocPayload};
use pauli_coinbase::book::now_millis;

use pauli_core::ClientOrderId;

use pauli_intent::budget::PilotBudget;
use pauli_intent::collection::project_snapshot;
use pauli_intent::decimal::ExactDecimal as D;
use pauli_intent::identity::ExecutionIdentity;
use pauli_intent::market::{MarketPolicy, ioc::Snapshot};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const POLICY: MarketPolicy = MarketPolicy {
    max_quote_age_ms: 5_000,
    max_round_trip_ms: 10_000,
    max_future_skew_ms: 2_000,
    max_spread_basis_points: 10,
};

const BPS: u16 = 2;
const USD: &str = "25.00";

struct Quote {
    order: IocPayload,
    size: D,
    limit: D,
    gross: D,
}

fn build(s: &Snapshot, now: u64, cap: &str, portfolio: &str) -> Result<Quote> {
    let plan = s.plan(now, POLICY, PilotBudget::from_usd(USD)?, BPS, cap)?;

    let intent = plan.intent(
        ExecutionIdentity::new("ioc-preview", "spot", portfolio)?,
        ClientOrderId::new(format!("ioc-preview-{now}-{}", std::process::id()))?,
    )?;

    let size = plan.sizing();
    let spec = intent.instrument();

    let order = IocPayload::new(
        intent.order(),
        spec,
        intent.identity().portfolio_id(),
        intent.post_only(),
    )?;

    Ok(Quote {
        order,
        size: D::from_units(size.quantity.lots(), spec.quantity_increment())?,
        limit: D::parse(&plan.limit_price())?,
        gross: size.limit_notional,
    })
}

fn fixture() -> Result<Quote> {
    let s = serde_json::from_str(include_str!("../fixtures/btc-ioc.json"))?;

    build(&s, 1200, "46930", "11111111-1111-1111-1111-111111111111")
}

fn view(cap: &str) -> Result<()> {
    pauli_coinbase::parse_increment(cap)?;

    let private = ReadOnlyClient::from_env_file(".env_dev")?;
    let public = PublicClient::new()?;

    let snap = private.collect_snapshot(&public, "BTC-USD")?;

    let product = snap.product.product.clone();
    let context = project_snapshot(snap)?.context;

    let mut s = Snapshot {
        product,
        book: public.get_top_of_book("BTC-USD")?,
    };

    let timer = std::time::Instant::now();
    let start = now_millis()?;

    let q = build(&s, start, cap, &context.binding.portfolio_id)?;

    checks::account(&context, &q, start)?;

    println!(
        "VIEW ONLY | BTC-USD BUY IOC | ask={} ceiling={cap}",
        s.book.ask_price
    );

    println!("limit={} BTC={} max_gross_usd={}", q.limit, q.size, q.gross);

    let response = private.preview_ioc(&q.order)?;

    let (total, fee) = checks::cost(&q, &response)?;

    let fresh = public.get_top_of_book("BTC-USD")?;

    let end = now_millis()?;

    if end < start
        || fresh.requested_at_ms < start
        || fresh.venue_time_ms < s.book.venue_time_ms
        || timer.elapsed().as_millis() > u128::from(POLICY.max_quote_age_ms)
    {
        return Err("preview window expired or clock reversed".into());
    }

    checks::account(&context, &q, end)?;

    checks::market(&s, &q, end, cap)?;

    s.book = fresh;

    checks::market(&s, &q, end, cap)?;

    println!(
        "fresh_ask={} preview_total_usd={total} fee_usd={fee}",
        s.book.ask_price
    );

    println!("VIEW-ONLY IOC PREVIEW PASSED");

    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();

    match args.as_slice() {
        [mode] if mode == "--offline" => {
            let q = fixture()?;

            println!("OFFLINE IOC FIXTURE | max_gross_usd={}", q.gross);

            println!("{}", serde_json::to_string_pretty(q.order.preview_body())?);
        }

        [mode, flag, cap] if mode == "--view-only" && flag == "--ceiling-usd" => view(cap)?,

        _ => {
            return Err("expected --offline or --view-only --ceiling-usd PRICE".into());
        }
    }

    println!("No approval, reservation, submission or cancellation.");

    Ok(())
}
