use std::io;

use planck_wire::{CancelReason, VenueMessage};

pub const MAKER_LOTS: u32 = 10;
pub const TAKER_LOTS: u32 = 4;
pub const PRICE_TICKS: i32 = 10_004;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CrashTerminalEvidence {
    pub venue_order_id: u64,
    pub cancelled_lots: u32,
}

impl CrashTerminalEvidence {
    pub fn receipt(&self) -> String {
        format!(
            concat!(
                "mode=planck-paper-crash-recovery\n",
                "failure_boundary=after_write_before_observation\n",
                "maker_order_id={}\n",
                "maker_order_lots={}\n",
                "maker_filled_lots=0\n",
                "maker_cancelled_lots={}\n",
                "maker_open_lots=0\n",
                "cancellation_reason=Disconnected\n",
                "control_order_submissions=0\n",
                "recovery_submission_requests=0\n",
                "recovery_cancellation_requests=0\n"
            ),
            self.venue_order_id, MAKER_LOTS, self.cancelled_lots,
        )
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Neither client may have persisted an order report at the
/// selected failure boundary.
pub fn verify_prefix(maker: &[VenueMessage], control: &[VenueMessage]) -> io::Result<()> {
    if !maker.is_empty() {
        return Err(invalid("maker already has an observed order report"));
    }

    if !control.is_empty() {
        return Err(invalid("control client has unexpected reports"));
    }

    Ok(())
}

/// The independently observed market-data order identifier
/// must match the acceptance and disconnect cancellation.
pub fn verify_terminal(
    maker: &[VenueMessage],
    control: &[VenueMessage],
    expected_client_id: u64,
    observed_venue_order_id: u64,
) -> io::Result<CrashTerminalEvidence> {
    if expected_client_id == 0 || observed_venue_order_id == 0 {
        return Err(invalid("invalid expected order identity"));
    }

    if !control.is_empty() {
        return Err(invalid("control client has unexpected reports"));
    }

    let [
        VenueMessage::OrderAccepted(accepted),
        VenueMessage::Canceled(cancelled),
    ] = maker
    else {
        return Err(invalid("expected exactly acceptance and cancellation"));
    };

    if accepted.client_order_id != expected_client_id {
        return Err(invalid("acceptance client-order identity mismatch"));
    }

    if accepted.order_id != observed_venue_order_id || cancelled.order_id != observed_venue_order_id
    {
        return Err(invalid("venue order identity does not match market data"));
    }

    if accepted.timestamp == 0 || cancelled.timestamp < accepted.timestamp {
        return Err(invalid("invalid acceptance or cancellation timestamp"));
    }

    if cancelled.reason != CancelReason::Disconnected {
        return Err(invalid("expected venue-generated disconnect cancellation"));
    }

    if cancelled.qty != MAKER_LOTS {
        return Err(invalid("disconnect cancellation did not remove all lots"));
    }

    Ok(CrashTerminalEvidence {
        venue_order_id: observed_venue_order_id,
        cancelled_lots: cancelled.qty,
    })
}

pub fn prefix_receipt() -> &'static str {
    concat!(
        "mode=planck-paper-crash-recovery\n",
        "maker_durable_reports=0\n",
        "control_durable_reports=0\n",
        "submission_requests=1\n",
        "cancellation_requests=0\n"
    )
}
