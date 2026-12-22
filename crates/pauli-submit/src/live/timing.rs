//! Three View-only venue rounds. No mutation transport or live approval.

mod clock;

use std::path::Path;
use std::time::Instant;

use serde_json::{Value, json};

use super::paths::checked_paths;
use super::validation::{LiveValidator, verify_scope};

use crate::account_lock::PortfolioLease;
use crate::approval::ApprovedPlan;
use crate::pilot::{PilotReview, cost};
use crate::trading::TradingSession;
use crate::{SubmitError, failure, now_millis};

use clock::Window;

pub fn measure(
    review: &PilotReview,
    env: &Path,
    claims: &Path,
    locks: &Path,
) -> Result<Value, SubmitError> {
    let timer = Instant::now();

    let start = now_millis()?;

    review.validate(start)?;

    let plan = review.plan();

    let mut window = Window::new(start, plan.expires_at_ms())?;

    let elapsed =
        || u64::try_from(timer.elapsed().as_millis()).map_err(|_| failure("timer overflow"));

    let (claims, locks) = checked_paths(claims, locks)?;

    let lease = PortfolioLease::acquire(locks, plan.portfolio_id())?;

    let admission = || review.check_local_admission(&claims, &lease, now_millis()?);

    admission()?;

    // PilotReview validates OfflineOnly.
    // This value never leaves memory.

    let budget = cost::budget_from_cents(review.retained_cost().budget_cents)?;

    let offline = ApprovedPlan::approve_budgeted(
        plan.clone(),
        "timing-probe",
        budget,
        &ApprovedPlan::budget_confirmation_text(plan, budget),
        now_millis()?,
    )?;

    let view = TradingSession::readonly_from_env_file(env)?;

    verify_scope(&view, plan)?;

    let validator = LiveValidator::new(&view, env, &claims, &lease)?;

    let setup = elapsed()?;

    window.sample(now_millis()?, setup)?;

    let mut previous = setup;

    let mut rounds = [0_u64; 3];

    for (i, ms) in rounds.iter_mut().enumerate() {
        let check = || {
            admission()?;

            validator.check_venue(&offline)
        };

        check().map_err(|e| {
            failure(format!(
                "venue round {} failed after {} ms: {e}",
                i + 1,
                timer.elapsed().as_millis()
            ))
        })?;

        let end = elapsed()?;

        window.sample(now_millis()?, end)?;

        *ms = end - previous;

        previous = end;
    }

    admission()?;

    let total = elapsed()?;

    let remaining = window.sample(now_millis()?, total)?;

    Ok(json!({
        "version": 1,
        "mode": "view-only-validation-timing",
        "product_id": plan.product_id(),
        "client_order_id": plan.client_order_id(),
        "budget_cents": budget.cents(),
        "review_digest": plan.digest(),
        "setup_ms": setup,
        "venue_rounds_ms": rounds,
        "final_admission_ms": total - previous,
        "total_ms": total,
        "initial_window_ms": plan.expires_at_ms() - start,
        "remaining_ms": remaining,
        "live_authorization": false,
        "order_claim_created": false,
        "submission_requests": 0,
        "cancellation_requests": 0
    }))
}
