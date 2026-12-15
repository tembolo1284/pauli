//! Offline normalization and preview of destination executions.
//!
//! No network requests, journal writes or live order operations occur.
//!
//! The caller supplies a previously established destination order ID.
//! Durable account identity and destination bindings are not implemented.
//!
//! A plan can contain only a subset of the destination's executions.
//! It does not establish completeness or authorize resumed trading.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;

use pauli_coinbase::history::HistoricalFill;
use pauli_coinbase::parse_increment;
use pauli_coinbase::reconciliation::order_lookup_path;
use pauli_core::execution::{ExecutionId, Fill};
use pauli_core::instrument::{DecimalIncrement, InstrumentSpec};
use pauli_core::lifecycle::{OrderEvent, TrackedOrder};
use pauli_core::{NewOrder, OrderKind, PriceTicks, Quantity, Side};

const MAX_SOURCE_FILLS: usize = 10_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconcileError(String);

impl fmt::Display for ReconcileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Error for ReconcileError {}

/// Normalized execution plus its original selected source fields.
///
/// The commission remains unvalidated source text. It is not posted
/// to balances or included in the core Fill.
///
/// Source evidence must be preserved by a future journal integration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveredExecution {
    pub fill: Fill,
    pub source: HistoricalFill,
}

#[derive(Debug)]
pub struct ExecutionPlan {
    order: NewOrder,
    executions: Vec<RecoveredExecution>,
    duplicate_reports: usize,
}

impl ExecutionPlan {
    pub fn executions(&self) -> &[RecoveredExecution] {
        &self.executions
    }

    pub fn duplicate_reports(&self) -> usize {
        self.duplicate_reports
    }

    /// Applies executions to a clone of the supplied tracked order.
    ///
    /// Errors leave the original unchanged. Existing execution IDs
    /// are checked by the core lifecycle's deduplication rules.
    ///
    /// No acknowledgment or terminal-state event is invented here.
    pub fn preview(&self, tracked: &TrackedOrder) -> Result<TrackedOrder, ReconcileError> {
        if tracked.order() != &self.order {
            return Err(failure("tracked order differs from planned order"));
        }

        let mut candidate = tracked.clone();

        for execution in &self.executions {
            candidate
                .apply(OrderEvent::Execution(execution.fill.clone()))
                .map_err(|error| failure(format!("execution preview failed: {error}")))?;
        }

        Ok(candidate)
    }
}

/// Builds a deterministic execution plan for one destination order.
///
/// All supplied records must belong to that order. Unrelated records
/// are rejected rather than silently ignored.
///
/// Source entry IDs become core execution IDs. Unsupported identifier
/// representations fail explicitly.
///
/// Only positive, base-sized executions are supported. Quote-sized
/// fills require a separate normalization policy.
pub fn build_execution_plan(
    spec: &InstrumentSpec,
    order: &NewOrder,
    venue_order_id: &str,
    source_fills: &[HistoricalFill],
) -> Result<ExecutionPlan, ReconcileError> {
    order_lookup_path(venue_order_id)
        .map_err(|_| failure("invalid destination order identifier"))?;

    spec.validate_order(order)
        .map_err(|error| failure(error.to_string()))?;

    if source_fills.len() > MAX_SOURCE_FILLS {
        return Err(failure("source fill limit exceeded"));
    }

    let expected_side = match order.side() {
        Side::Buy => "BUY",
        Side::Sell => "SELL",
    };

    let mut unique: BTreeMap<String, HistoricalFill> = BTreeMap::new();
    let mut duplicate_reports = 0;

    for source in source_fills {
        if source.order_id != venue_order_id {
            return Err(failure("fill belongs to another destination order"));
        }

        if source.product_id != spec.destination_symbol() {
            return Err(failure("fill product does not match metadata"));
        }

        if source.side != expected_side {
            return Err(failure("fill side does not match local order"));
        }

        if source.size_in_quote {
            return Err(failure("quote-sized fills are not supported"));
        }

        if source.entry_id.is_empty() || source.trade_id.is_empty() {
            return Err(failure("fill is missing execution identity"));
        }

        if let Some(existing) = unique.get(&source.entry_id) {
            if existing != source {
                return Err(failure(
                    "conflicting source reports share an execution entry ID",
                ));
            }

            duplicate_reports += 1;
        } else {
            unique.insert(source.entry_id.clone(), source.clone());
        }
    }

    let mut executions = Vec::with_capacity(unique.len());
    let mut total_lots = 0_u64;

    // BTreeMap provides deterministic entry-ID order. This is not
    // claimed to be destination execution-time order.
    for source in unique.into_values() {
        let lots = exact_count(&source.size, spec.quantity_increment())?;

        let ticks = exact_count(&source.price, spec.price_increment())?;

        let quantity = Quantity::new(lots).map_err(|error| failure(error.to_string()))?;

        let price = PriceTicks::new(ticks).map_err(|error| failure(error.to_string()))?;

        if let OrderKind::Limit { price: limit } = order.kind() {
            let violates_limit = match order.side() {
                Side::Buy => price > limit,
                Side::Sell => price < limit,
            };

            if violates_limit {
                return Err(failure("execution price violates order limit"));
            }
        }

        total_lots = total_lots
            .checked_add(lots)
            .ok_or_else(|| failure("execution quantity sum overflow"))?;

        if total_lots > order.quantity().lots() {
            return Err(failure("source executions exceed order quantity"));
        }

        let execution_id = ExecutionId::new(source.entry_id.clone())
            .map_err(|_| failure("unsupported execution identifier"))?;

        let fill = Fill::new(
            order.client_order_id().clone(),
            execution_id,
            quantity,
            price,
        );

        executions.push(RecoveredExecution { fill, source });
    }

    Ok(ExecutionPlan {
        order: order.clone(),
        executions,
        duplicate_reports,
    })
}

/// Converts a positive decimal value into an exact increment count.
///
/// No rounding or floating-point operations occur.
fn exact_count(value: &str, increment: DecimalIncrement) -> Result<u64, ReconcileError> {
    let value =
        parse_increment(value).map_err(|_| failure("unsupported positive execution decimal"))?;

    let scale = value.scale().max(increment.scale());

    // Each coefficient is u64 and each scaling factor is at most 10^18.
    // Their products fit in u128.
    let numerator = u128::from(value.atoms()) * 10_u128.pow(scale - value.scale());

    let denominator = u128::from(increment.atoms()) * 10_u128.pow(scale - increment.scale());

    if numerator % denominator != 0 {
        return Err(failure(
            "execution value is not an exact multiple of its increment",
        ));
    }

    let count = u64::try_from(numerator / denominator)
        .map_err(|_| failure("execution increment count exceeds u64"))?;

    if count == 0 {
        return Err(failure("execution increment count must be positive"));
    }

    Ok(count)
}

fn failure(message: impl Into<String>) -> ReconcileError {
    ReconcileError(message.into())
}
