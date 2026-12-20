//! Coinbase pilot review and read-only rehearsal.
//!
//! Offline:
//! pilot_review --review EVIDENCE PRODUCT BUDGET_USD
//!
//! Authenticated read-only rehearsal:
//! pilot_review --rehearse EVIDENCE PRODUCT BUDGET_USD
//!     ENV_FILE CLAIM_DIR LOCK_DIR
//!
//! Neither mode creates a live order approval or claim.

use std::error::Error;

use pauli_submit::now_millis;
use pauli_submit::pilot::PilotReview;
use serde_json::json;

fn main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();

    match arguments.as_slice() {
        [mode, evidence, product, budget] if mode == "--review" => {
            let review = PilotReview::load(evidence, product, budget, now_millis()?)?;

            let report = json!({
                "mode": "offline-pilot-review",
                "product_id": review.plan().product_id(),
                "client_order_id": review.plan().client_order_id(),
                "expires_at_ms": review.plan().expires_at_ms(),
                "review_digest": review.plan().digest(),
                "order_payload": review.plan().payload(),
                "cost": review.retained_cost(),
                "live_authorization": false,
                "submission_requests": 0,
                "cancellation_requests": 0,
            });

            println!("{}", serde_json::to_string_pretty(&report)?,);

            Ok(())
        }

        #[cfg(feature = "live-trading")]
        [mode, evidence, product, budget, env, claims, locks] if mode == "--rehearse" => {
            let review = PilotReview::load(evidence, product, budget, now_millis()?)?;

            let report = pauli_submit::pilot::venue::rehearse(&review, env, claims, locks)?;

            println!("{}", serde_json::to_string_pretty(&report)?,);

            Ok(())
        }

        _ => Err(concat!(
            "expected --review EVIDENCE PRODUCT BUDGET_USD ",
            "or --rehearse EVIDENCE PRODUCT BUDGET_USD ",
            "ENV_FILE CLAIM_DIR LOCK_DIR ",
            "(rehearsal requires live-trading feature)"
        )
        .into()),
    }
}
