//! Comparison of recovered executions with a destination order report.
//!
//! Agreement is an observation, not permission to resume trading.
//! The destination report and execution history may have been fetched
//! at different times.

use pauli_coinbase::history::HistoricalOrder;
use pauli_coinbase::reconciliation::{OrderExpectation, assess_order};
use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::lifecycle::TrackedOrder;

use crate::{ExecutionPlan, ReconcileError, exact_count, failure};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuantityAgreement {
    Equal,
    MissingExecutions { lots: u64 },
    LocalAhead { lots: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusAgreement {
    Consistent,
    Unresolved,
    Conflict,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CumulativeAssessment {
    pub destination_lots: u64,
    pub recovered_lots: u64,
    pub quantity: QuantityAgreement,
    pub status: StatusAgreement,
}

impl CumulativeAssessment {
    /// True only for quantity and selected status consistency.
    ///
    /// This does not establish balance, fee, account or live-state
    /// reconciliation.
    pub fn is_consistent(&self) -> bool {
        self.quantity == QuantityAgreement::Equal && self.status == StatusAgreement::Consistent
    }
}

/// Previews execution recovery and compares the resulting total with
/// the destination's cumulative base filled_size.
///
/// The caller must establish that filled_size represents base units
/// for the destination product and order type.
pub fn check_cumulative(
    spec: &InstrumentSpec,
    plan: &ExecutionPlan,
    tracked: &TrackedOrder,
    destination: &HistoricalOrder,
) -> Result<CumulativeAssessment, ReconcileError> {
    spec.validate_order(tracked.order())
        .map_err(|error| failure(error.to_string()))?;

    let expected = OrderExpectation::new(
        plan.venue_order_id(),
        tracked.order().client_order_id().clone(),
        spec.destination_symbol(),
        tracked.order().side(),
    )
    .map_err(|error| failure(error.to_string()))?;

    assess_order(&expected, destination.clone()).map_err(|error| failure(error.to_string()))?;

    let candidate = plan.preview(tracked)?;

    let destination_lots = cumulative_count(&destination.filled_size, spec.quantity_increment())?;

    let order_lots = tracked.order().quantity().lots();

    if destination_lots > order_lots {
        return Err(failure(
            "destination cumulative quantity exceeds local order quantity",
        ));
    }

    let recovered_lots = candidate.filled_lots();

    let quantity = match recovered_lots.cmp(&destination_lots) {
        std::cmp::Ordering::Equal => QuantityAgreement::Equal,
        std::cmp::Ordering::Less => QuantityAgreement::MissingExecutions {
            lots: destination_lots - recovered_lots,
        },
        std::cmp::Ordering::Greater => QuantityAgreement::LocalAhead {
            lots: recovered_lots - destination_lots,
        },
    };

    let status = match destination.status.as_str() {
        "FILLED" if destination_lots == order_lots => StatusAgreement::Consistent,
        "FILLED" => StatusAgreement::Conflict,

        "OPEN" | "CANCELLED" | "EXPIRED" if destination_lots < order_lots => {
            StatusAgreement::Consistent
        }

        "OPEN" | "CANCELLED" | "EXPIRED" => StatusAgreement::Conflict,

        "FAILED" if destination_lots == 0 => StatusAgreement::Consistent,

        _ => StatusAgreement::Unresolved,
    };

    Ok(CumulativeAssessment {
        destination_lots,
        recovered_lots,
        quantity,
        status,
    })
}

/// Cumulative totals may be zero, unlike individual executions.
fn cumulative_count(value: &str, increment: DecimalIncrement) -> Result<u64, ReconcileError> {
    if value.is_empty() || value.len() > 40 {
        return Err(failure("invalid cumulative decimal length"));
    }

    let (whole, fraction) = match value.split_once('.') {
        Some((whole, fraction)) => {
            if fraction.is_empty() {
                return Err(failure("empty cumulative decimal fraction"));
            }
            (whole, fraction)
        }
        None => (value, ""),
    };

    if whole.is_empty()
        || fraction.len() > 18
        || !whole.bytes().all(|byte| byte.is_ascii_digit())
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(failure("invalid cumulative fixed decimal"));
    }

    if whole
        .bytes()
        .chain(fraction.bytes())
        .all(|byte| byte == b'0')
    {
        return Ok(0);
    }

    exact_count(value, increment)
}
