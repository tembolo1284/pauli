//! Independent contract for interrupted paper execution.
//!
//! A taker execution can establish evidence of a trade,
//! but it cannot substitute for the maker's own durable
//! execution report.

use std::io;

use planck_wire::{CancelReason, Liquidity, VenueMessage};

use crate::contract::{
    CANCEL_LOTS, MAKER_LOTS, MatchedTrade, PRICE_TICKS, TAKER_LOTS, TerminalEvidence,
    verify_maker_working, verify_partial, verify_terminal,
};

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InterruptedEvidence {
    pub expected_trade: MatchedTrade,
}

impl InterruptedEvidence {
    pub fn receipt(self) -> String {
        format!(
            concat!(
                "mode=planck-paper-interruption-prefix\n",
                "maker_order_id={}\n",
                "taker_order_id={}\n",
                "match_id={}\n",
                "price_ticks={}\n",
                "taker_filled_lots={}\n",
                "maker_durable_reports=1\n",
                "taker_durable_reports=2\n",
                "maker_execution_observed=false\n",
                "maker_cancellation_observed=false\n",
            ),
            self.expected_trade.maker_order_id,
            self.expected_trade.taker_order_id,
            self.expected_trade.match_id,
            self.expected_trade.price_ticks,
            self.expected_trade.filled_lots,
        )
    }
}

/// Verify the intentional interruption boundary.
///
/// The maker has persisted only acceptance. The taker has
/// persisted its acceptance and full execution.
pub fn verify_interrupted(
    maker_reports: &[VenueMessage],
    taker_reports: &[VenueMessage],
    maker_client_id: u64,
    taker_client_id: u64,
) -> io::Result<InterruptedEvidence> {
    let maker_order_id = verify_maker_working(maker_reports, maker_client_id)?;

    let [accepted, executed] = taker_reports else {
        return Err(invalid("expected taker acceptance and full execution"));
    };

    let VenueMessage::OrderAccepted(taker) = *accepted else {
        return Err(invalid("missing taker acceptance"));
    };

    let VenueMessage::Executed(fill) = *executed else {
        return Err(invalid("missing taker execution"));
    };

    if taker_client_id == 0
        || taker.client_order_id != taker_client_id
        || taker.order_id == 0
        || taker.order_id == maker_order_id
        || taker.timestamp == 0
    {
        return Err(invalid("invalid taker acceptance identity"));
    }

    if fill.order_id != taker.order_id
        || fill.match_id == 0
        || fill.timestamp == 0
        || fill.liquidity != Liquidity::Taker
        || fill.price != PRICE_TICKS
        || fill.qty != TAKER_LOTS
        || fill.leaves != 0
    {
        return Err(invalid("unexpected taker execution"));
    }

    Ok(InterruptedEvidence {
        expected_trade: MatchedTrade {
            maker_order_id,
            taker_order_id: taker.order_id,
            match_id: fill.match_id,
            price_ticks: fill.price,
            filled_lots: fill.qty,
        },
    })
}

/// Verify the final state after the missing maker execution
/// and disconnect cancellation have been recovered.
pub fn verify_disconnected(
    maker_reports: &[VenueMessage],
    taker_reports: &[VenueMessage],
    maker_client_id: u64,
    taker_client_id: u64,
) -> io::Result<TerminalEvidence> {
    let [accepted, executed, cancelled] = maker_reports else {
        return Err(invalid(
            "expected acceptance, execution and disconnect cancellation",
        ));
    };

    let interrupted = verify_interrupted(
        &[*accepted],
        taker_reports,
        maker_client_id,
        taker_client_id,
    )?;

    let trade = verify_partial(
        &[*accepted, *executed],
        taker_reports,
        maker_client_id,
        taker_client_id,
    )?;

    if trade != interrupted.expected_trade {
        return Err(invalid(
            "recovered trade differs from interruption evidence",
        ));
    }

    let VenueMessage::Canceled(cancel) = *cancelled else {
        return Err(invalid("missing disconnect cancellation report"));
    };

    if cancel.order_id != trade.maker_order_id
        || cancel.reason != CancelReason::Disconnected
        || cancel.qty != CANCEL_LOTS
        || cancel.timestamp == 0
    {
        return Err(invalid("invalid disconnect cancellation evidence"));
    }

    if trade.filled_lots.checked_add(cancel.qty) != Some(MAKER_LOTS) {
        return Err(invalid("recovered quantity conservation failed"));
    }

    // Explicit cancellation and disconnect cancellation
    // must remain distinct lifecycle outcomes.
    if verify_terminal(
        maker_reports,
        taker_reports,
        maker_client_id,
        taker_client_id,
    )
    .is_ok()
    {
        return Err(invalid(
            "disconnect cancellation was treated as explicit cancellation",
        ));
    }

    Ok(TerminalEvidence {
        trade,
        cancelled_lots: cancel.qty,
    })
}

pub fn terminal_receipt(evidence: TerminalEvidence) -> String {
    format!(
        concat!(
            "scenario=disconnect-recovery\n",
            "{}",
            "maker_cancel_reason=disconnected\n",
            "explicit_cancellation_requests=0\n",
        ),
        evidence.receipt(),
    )
}
