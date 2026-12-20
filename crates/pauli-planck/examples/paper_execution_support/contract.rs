//! Independent execution contract for the two-client paper scenario.
//!
//! This is intentionally stricter than a general venue reconciler:
//! the experiment expects exactly one trade and one explicit
//! cancellation of the maker's residual quantity.

use std::io;

use planck_wire::{
    CancelReason, Executed, Liquidity, OrderAccepted, VenueMessage,
};

pub const PRICE_TICKS: i32 = 10_004;
pub const MAKER_LOTS: u32 = 10;
pub const TAKER_LOTS: u32 = 4;
pub const CANCEL_LOTS: u32 = MAKER_LOTS - TAKER_LOTS;

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatchedTrade {
    pub maker_order_id: u64,
    pub taker_order_id: u64,
    pub match_id: u64,
    pub price_ticks: i32,
    pub filled_lots: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalEvidence {
    pub trade: MatchedTrade,
    pub cancelled_lots: u32,
}

impl TerminalEvidence {
    /// Deterministic economic receipt for comparison across
    /// independent processes.
    ///
    /// This receipt is supplementary evidence only. The
    /// recovered journals remain authoritative.
    pub fn receipt(self) -> String {
        format!(
            concat!(
                "mode=planck-paper-execution\n",
                "maker_order_id={}\n",
                "taker_order_id={}\n",
                "match_id={}\n",
                "price_ticks={}\n",
                "maker_order_lots={}\n",
                "maker_filled_lots={}\n",
                "maker_cancelled_lots={}\n",
                "maker_open_lots=0\n",
                "taker_order_lots={}\n",
                "taker_filled_lots={}\n",
                "taker_open_lots=0\n",
            ),
            self.trade.maker_order_id,
            self.trade.taker_order_id,
            self.trade.match_id,
            self.trade.price_ticks,
            MAKER_LOTS,
            self.trade.filled_lots,
            self.cancelled_lots,
            TAKER_LOTS,
            self.trade.filled_lots,
        )
    }
}

fn require_acceptance(
    message: VenueMessage,
    expected_id: u64,
) -> io::Result<OrderAccepted> {
    let VenueMessage::OrderAccepted(accepted) = message else {
        return Err(invalid("expected order acceptance"));
    };

    if expected_id == 0
        || accepted.client_order_id != expected_id
        || accepted.order_id == 0
        || accepted.timestamp == 0
    {
        return Err(invalid("invalid order acceptance identity"));
    }

    Ok(accepted)
}

fn require_execution(
    message: VenueMessage,
    accepted: OrderAccepted,
    expected_liquidity: Liquidity,
    expected_leaves: u32,
) -> io::Result<Executed> {
    let VenueMessage::Executed(execution) = message else {
        return Err(invalid("expected an execution report"));
    };

    if execution.order_id != accepted.order_id
        || execution.match_id == 0
        || execution.timestamp == 0
    {
        return Err(invalid("invalid execution identity"));
    }

    if execution.price != PRICE_TICKS
        || execution.qty != TAKER_LOTS
        || execution.leaves != expected_leaves
        || execution.liquidity != expected_liquidity
    {
        return Err(invalid("unexpected execution economics"));
    }

    Ok(execution)
}

/// The maker must be accepted before the taker is submitted.
pub fn verify_maker_working(
    reports: &[VenueMessage],
    client_order_id: u64,
) -> io::Result<u64> {
    let [accepted] = reports else {
        return Err(invalid(
            "expected exactly one maker acceptance report",
        ));
    };

    Ok(
        require_acceptance(*accepted, client_order_id)?
            .order_id,
    )
}

/// Verify one match across independent venue sessions.
///
/// Venue order IDs differ, but the trade's match ID,
/// execution price and executed quantity must agree.
pub fn verify_partial(
    maker_reports: &[VenueMessage],
    taker_reports: &[VenueMessage],
    maker_client_id: u64,
    taker_client_id: u64,
) -> io::Result<MatchedTrade> {
    let [maker_accepted, maker_executed] = maker_reports else {
        return Err(invalid(
            "expected maker acceptance and partial fill",
        ));
    };

    let [taker_accepted, taker_executed] = taker_reports else {
        return Err(invalid(
            "expected taker acceptance and full fill",
        ));
    };

    let maker = require_acceptance(
        *maker_accepted,
        maker_client_id,
    )?;

    let taker = require_acceptance(
        *taker_accepted,
        taker_client_id,
    )?;

    if maker.order_id == taker.order_id {
        return Err(invalid(
            "maker and taker share a venue order ID",
        ));
    }

    let maker_fill = require_execution(
        *maker_executed,
        maker,
        Liquidity::Maker,
        CANCEL_LOTS,
    )?;

    let taker_fill = require_execution(
        *taker_executed,
        taker,
        Liquidity::Taker,
        0,
    )?;

    if maker_fill.match_id != taker_fill.match_id {
        return Err(invalid(
            "maker and taker match identifiers disagree",
        ));
    }

    Ok(MatchedTrade {
        maker_order_id: maker.order_id,
        taker_order_id: taker.order_id,
        match_id: maker_fill.match_id,
        price_ticks: maker_fill.price,
        filled_lots: maker_fill.qty,
    })
}

/// An explicit venue cancellation report is mandatory.
///
/// Disconnect cancellation, cancellation rejection and
/// missing responses do not satisfy this experiment.
pub fn verify_terminal(
    maker_reports: &[VenueMessage],
    taker_reports: &[VenueMessage],
    maker_client_id: u64,
    taker_client_id: u64,
) -> io::Result<TerminalEvidence> {
    let Some((last, maker_prefix)) = maker_reports.split_last()
    else {
        return Err(invalid("maker report history is empty"));
    };

    let trade = verify_partial(
        maker_prefix,
        taker_reports,
        maker_client_id,
        taker_client_id,
    )?;

    let VenueMessage::Canceled(cancelled) = *last else {
        return Err(invalid(
            "expected explicit maker cancellation report",
        ));
    };

    if cancelled.order_id != trade.maker_order_id
        || cancelled.reason != CancelReason::UserRequested
        || cancelled.qty != CANCEL_LOTS
        || cancelled.timestamp == 0
    {
        return Err(invalid(
            "unexpected maker cancellation evidence",
        ));
    }

    if trade.filled_lots.checked_add(cancelled.qty)
        != Some(MAKER_LOTS)
    {
        return Err(invalid(
            "maker quantity conservation failed",
        ));
    }

    Ok(TerminalEvidence {
        trade,
        cancelled_lots: cancelled.qty,
    })
}
