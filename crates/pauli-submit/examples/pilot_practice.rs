//! Terminal practice using one OfflineOnly draft. Never persist approval.
mod pilot_prompt;

use pauli_intent::budget::PilotBudget;
use pauli_submit::pilot::PilotReview;
use pilot_prompt::{Result, clock::Clock, prompt};
use serde_json::{Value, json};
use std::{io, path::Path};

#[cfg(feature = "live-trading")]
fn probe(review: &PilotReview) -> Result<Value> {
    use pauli_submit::live::{paths::pilot_paths, timing::measure};
    let state = Path::new("artifacts/coinbase-live");
    let (claims, locks) = pilot_paths(&state.join("claims"), &state.join("locks"))?;
    Ok(measure(review, Path::new(".env_dev"), &claims, &locks)?)
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [mode, file] = args.as_slice() else {
        return Err("expected --offline-practice or --practice-only and PREVIEW".into());
    };
    type Probe = fn(&PilotReview) -> Result<Value>;
    let (label, run): (&str, Probe) = match mode.as_str() {
        "--offline-practice" => ("offline-practice", |_| Ok(Value::Null)),
        #[cfg(feature = "live-trading")]
        "--practice-only" => ("view-only-practice", probe),
        _ => return Err("unsupported practice mode or missing live-trading feature".into()),
    };
    let evidence = Path::new(file);
    if !evidence.symlink_metadata()?.is_file() {
        return Err("regular preview required".into());
    }
    let mut clock = Clock::begin()?;
    let review = PilotReview::load(evidence, "BTC-USD", "25.00", clock.start)?;
    let plan = review.plan();
    let expiry = plan.expires_at_ms();
    let budget = PilotBudget::from_usd("25.00")?;
    let (_, input_ms) = prompt(&review, plan, budget, &mut clock, io::stderr().lock())?;
    pilot_prompt::recheck(evidence, &review, "25.00", clock.start)?;
    let (_, review_ms, _) = clock.sample(expiry)?;
    let timing = run(&review)?;
    let (now, total, mut left) = clock.sample(expiry)?;
    if !timing.is_null() {
        left = left.min(
            timing["remaining_ms"]
                .as_u64()
                .ok_or("missing probe time")?,
        );
    }
    review.validate(now)?;
    println!(
        "{}",
        json!({
            "version":1, "mode":label, "client_order_id":plan.client_order_id(),
            "product_id":plan.product_id(), "budget_cents":budget.cents(),
            "review_digest":plan.digest(), "initial_window_ms":expiry-clock.start,
            "input_ms":input_ms, "review_ms":review_ms, "total_ms":total,
            "remaining_ms":left, "timing":timing, "live_authorization":false,
            "order_claim_created":false, "submission_requests":0, "cancellation_requests":0
        })
    );
    Ok(())
}
