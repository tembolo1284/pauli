//! Single-attempt supervised execution orchestration.
//!
//! The permit is consumed. A durable send-start marker must succeed
//! before transport invocation.
//!
//! After transport invocation, an outcome-storage error is returned
//! alongside the classified response rather than replacing it.

use std::path::PathBuf;

use pauli_coinbase::submission::{
    SubmissionExpectation, SubmissionOutcome, UncertainReason, classify_response,
};
use pauli_core::{ClientOrderId, Side};

use crate::final_checks::FinalValidator;
use crate::guard::SendPermit;
use crate::plan::PlanMode;
use crate::transport::{SubmissionTransport, TransportMode};
use crate::{SubmitError, failure, now_millis};

pub trait Clock {
    fn now_ms(&mut self) -> Result<u64, SubmitError>;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&mut self) -> Result<u64, SubmitError> {
        now_millis()
    }
}

#[derive(Debug)]
pub enum ExecutionDisposition {
    NotSentThisRun { reason: String },
    Attempted(SubmissionOutcome),
}

#[derive(Debug)]
pub struct ExecutionReceipt {
    pub disposition: ExecutionDisposition,
    pub outcome_record: Result<PathBuf, SubmitError>,
}

pub fn execute_once<T, V, C>(
    permit: SendPermit,
    transport: &mut T,
    validator: &mut V,
    clock: &mut C,
) -> ExecutionReceipt
where
    T: SubmissionTransport,
    V: FinalValidator,
    C: Clock,
{
    let now = match clock.now_ms() {
        Ok(now) => now,
        Err(error) => {
            return ExecutionReceipt {
                disposition: ExecutionDisposition::NotSentThisRun {
                    reason: error.to_string(),
                },
                outcome_record: Err(error),
            };
        }
    };

    let mode_matches = matches!(
        (permit.mode(), transport.mode()),
        (PlanMode::OfflineOnly, TransportMode::Simulator)
            | (PlanMode::SupervisedLive, TransportMode::Live)
    );

    if !mode_matches {
        return not_sent(permit, "plan and transport modes differ", now);
    }

    if let Err(error) = validator.check(permit.approved_plan(), transport.mode(), now) {
        return not_sent(permit, &error.to_string(), now);
    }

    let client_id = match ClientOrderId::new(permit.approved_plan().plan().client_order_id()) {
        Ok(id) => id,
        Err(error) => {
            return not_sent(permit, &error.to_string(), now);
        }
    };

    let expected = match SubmissionExpectation::new(
        client_id,
        permit.approved_plan().plan().product_id(),
        Side::Buy,
    ) {
        Ok(expected) => expected,
        Err(error) => {
            return not_sent(permit, &error.to_string(), now);
        }
    };

    if let Err(error) = permit.mark_send_started(now) {
        return not_sent(permit, &error.to_string(), now);
    }

    let before_send = match clock.now_ms() {
        Ok(now) => now,
        Err(error) => {
            return ExecutionReceipt {
                disposition: ExecutionDisposition::NotSentThisRun {
                    reason: error.to_string(),
                },
                outcome_record: Err(error),
            };
        }
    };

    // A regressed time cannot safely timestamp a no-send record either.
    if before_send < now {
        let error = failure(format!(
            "clock reversed after send marker ({now} -> {before_send}). Preserve the claim"
        ));
        return ExecutionReceipt {
            disposition: ExecutionDisposition::NotSentThisRun {
                reason: error.to_string(),
            },
            outcome_record: Err(error),
        };
    }

    if let Err(error) = permit.approved_plan().validate(before_send) {
        return not_sent(permit, &error.to_string(), before_send);
    }

    // Recheck freshness and constraints after marker synchronization.
    if let Err(error) = validator.check(permit.approved_plan(), transport.mode(), before_send) {
        return not_sent(permit, &error.to_string(), before_send);
    }

    let outcome = match transport.submit_once(permit.approved_plan().plan().payload()) {
        Ok(reply) => classify_response(&expected, reply.status, &reply.body),
        Err(_) => SubmissionOutcome::Uncertain(UncertainReason::TransportFailure),
    };

    let outcome_record = match clock.now_ms() {
        // Keep the classification even when the clock cannot timestamp it.
        // Leave the marker readable for recovery by original client ID.
        Ok(end) if end < before_send => Err(failure(format!(
            "clock reversed after submission ({before_send} -> {end}). Preserve response and resolve identity"
        ))),
        Ok(end) => permit.record_outcome(outcome.clone(), end),
        Err(error) => Err(failure(format!(
            "response retained but outcome timestamp failed: {error}"
        ))),
    };

    ExecutionReceipt {
        disposition: ExecutionDisposition::Attempted(outcome),
        outcome_record,
    }
}

fn not_sent(permit: SendPermit, reason: &str, now_ms: u64) -> ExecutionReceipt {
    let outcome_record = permit.record_not_sent(reason, now_ms);

    ExecutionReceipt {
        disposition: ExecutionDisposition::NotSentThisRun {
            reason: reason.to_owned(),
        },
        outcome_record,
    }
}
