//! Offline classification of fictional submission responses.
//!
//! No credentials, network requests or journal writes are used.

use std::error::Error;

use pauli_coinbase::submission::{
    SubmissionExpectation, SubmissionOutcome, UncertainReason, classify_response,
};
use pauli_core::{ClientOrderId, Side};
use serde_json::Value;

fn main() -> Result<(), Box<dyn Error>> {
    let fixture: Value = serde_json::from_str(include_str!("../fixtures/submissions.json"))?;

    let expected =
        SubmissionExpectation::new(ClientOrderId::new("client-1")?, "BTC-USD", Side::Buy)?;

    for name in ["accepted", "declined", "duplicate"] {
        let body = serde_json::to_vec(&fixture[name])?;
        let outcome = classify_response(&expected, 200, &body);

        println!(
            "Scenario={name} outcome={outcome:?} recovery={:?}",
            outcome.recovery_action(),
        );
    }

    let timeout = SubmissionOutcome::Uncertain(UncertainReason::TransportFailure);

    println!("Scenario=timeout recovery={:?}", timeout.recovery_action(),);

    let malformed = classify_response(&expected, 200, b"incomplete");

    println!(
        "Scenario=malformed recovery={:?}",
        malformed.recovery_action(),
    );

    println!("Offline classification complete; no requests sent.");

    Ok(())
}
