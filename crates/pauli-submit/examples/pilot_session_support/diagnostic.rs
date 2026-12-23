//! Supplemental evidence only. Recovery always uses the original claim.
use super::{Result, files};
use pauli_coinbase::submission::SubmissionOutcome;
use pauli_submit::SubmitError;
use pauli_submit::execution::ExecutionDisposition;
use serde_json::json;
use std::path::Path;

pub fn save(
    dir: &Path,
    digest: &str,
    client: &str,
    disposition: &ExecutionDisposition,
    error: &SubmitError,
) -> Result<()> {
    let observed = match disposition {
        ExecutionDisposition::NotSentThisRun { reason } => {
            json!({"kind":"not_sent_this_run","reason":reason})
        }
        ExecutionDisposition::Attempted(outcome) => match outcome {
            SubmissionOutcome::Accepted(order) => json!({
                "kind":"accepted", "venue_order_id":order.venue_order_id,
                "client_order_id":order.client_order_id.as_str(),
                "product_id":order.product_id,"side":format!("{:?}",order.side)
            }),
            SubmissionOutcome::Declined(d) => json!({"kind":"declined","code":d.code}),
            SubmissionOutcome::Uncertain(u) => {
                json!({"kind":"uncertain","reason":format!("{u:?}")})
            }
        },
    };
    files::save(
        dir,
        "response-review.json",
        &json!({
            "mode":"diagnostic-only", "plan_digest":digest, "client_order_id":client,
            "observed":observed, "record_error":error.to_string(),
            "resend_authorized":false
        }),
    )
}
