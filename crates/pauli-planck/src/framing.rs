//! Bounded reading and canonical encoding of Planck messages.
//!
//! After a read error, the caller must discard the connection.
//! Continuing from an unknown position in a TCP stream is unsafe.

use std::io::Read;

use planck_wire::{HEADER_SIZE, MAX_MESSAGE_SIZE, VenueMessage, next_frame};

use crate::PlanckError;

/// Read exactly one venue message.
///
/// The header is validated before reading the message body.
/// No allocation depends on an untrusted wire length.
pub fn read_venue_message<R: Read>(reader: &mut R) -> Result<VenueMessage, PlanckError> {
    let mut buffer = [0_u8; MAX_MESSAGE_SIZE];

    reader.read_exact(&mut buffer[..HEADER_SIZE])?;

    // Validates the message type, declared length, and reserved
    // header byte even when the complete body is not available.
    next_frame(&buffer[..HEADER_SIZE])?;

    let length = usize::from(u16::from_le_bytes([buffer[0], buffer[1]]));

    if !(HEADER_SIZE..=MAX_MESSAGE_SIZE).contains(&length) {
        return Err(PlanckError::InvalidState(
            "wire length exceeds supported bounds",
        ));
    }

    reader.read_exact(&mut buffer[HEADER_SIZE..length])?;

    decode_exact(&buffer[..length])
}

/// Decode exactly one complete venue message.
///
/// Trailing bytes are not accepted.
pub fn decode_exact(bytes: &[u8]) -> Result<VenueMessage, PlanckError> {
    let frame = next_frame(bytes)?.ok_or(PlanckError::InvalidState("incomplete venue message"))?;

    if frame.bytes.len() != bytes.len() {
        return Err(PlanckError::InvalidState(
            "unexpected trailing message bytes",
        ));
    }

    Ok(VenueMessage::decode(frame)?)
}

/// Encode only numbered execution reports.
///
/// Login, heartbeat and logout messages are not execution
/// reports and must not enter the report journal.
pub fn encode_report(message: &VenueMessage) -> Result<Vec<u8>, PlanckError> {
    let bytes = match message {
        VenueMessage::OrderAccepted(report) => report.to_bytes().to_vec(),
        VenueMessage::OrderRejected(report) => report.to_bytes().to_vec(),
        VenueMessage::Executed(report) => report.to_bytes().to_vec(),
        VenueMessage::Canceled(report) => report.to_bytes().to_vec(),
        VenueMessage::CancelRejected(report) => report.to_bytes().to_vec(),
        _ => {
            return Err(PlanckError::InvalidState("not a numbered execution report"));
        }
    };

    Ok(bytes)
}

pub fn decode_report(bytes: &[u8]) -> Result<VenueMessage, PlanckError> {
    let message = decode_exact(bytes)?;

    if !message.is_report() {
        return Err(PlanckError::InvalidState(
            "journal entry is not an execution report",
        ));
    }

    Ok(message)
}
