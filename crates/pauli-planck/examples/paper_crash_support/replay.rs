use pauli_planck::{ReportJournal, TcpSession};
use planck_wire::VenueMessage;

use crate::orders::WIRE_ID;
use crate::store::{LabResult, invalid, receive_report, require_ready};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplayObservation {
    pub retained_reports: usize,
    pub live_reports: usize,
}

pub fn recover_maker(
    session: &mut TcpSession<'_>,
    reports: &mut ReportJournal,
) -> LabResult<ReplayObservation> {
    if !reports.reports().is_empty() {
        return Err(invalid("crash recovery expected an empty report history").into());
    }

    if !session.is_open() {
        return Err(invalid("recovery session is not open").into());
    }

    if session.idle_timeout_ms() != 0 {
        return Err(invalid("unexpected laboratory idle timeout").into());
    }

    if session.venue_high_water() != WIRE_ID {
        return Err(invalid("venue client-order high-water mismatch").into());
    }

    if session.checkpoint() != reports.checkpoint() {
        return Err(invalid("session and durable checkpoint disagree").into());
    }

    if session.replay_complete() {
        return Err(invalid("venue did not retain the missing acceptance").into());
    }

    let mut observation = ReplayObservation {
        retained_reports: 0,
        live_reports: 0,
    };

    for expected_sequence in 1_u64..=2 {
        let retained = !session.replay_complete();

        receive_report(session, reports)?;

        let record = reports
            .reports()
            .last()
            .ok_or_else(|| invalid("missing recovered report"))?;

        if record.sequence != expected_sequence {
            return Err(invalid("recovered report sequence mismatch").into());
        }

        match (expected_sequence, record.message) {
            (1, VenueMessage::OrderAccepted(_)) => {
                if !retained {
                    return Err(invalid("acceptance was not a retained report").into());
                }
            }
            (2, VenueMessage::Canceled(_)) => {}
            _ => {
                return Err(invalid("unexpected report during crash recovery").into());
            }
        }

        if retained {
            observation.retained_reports += 1;
        } else {
            observation.live_reports += 1;
        }
    }

    require_ready(session, WIRE_ID)?;

    if session.checkpoint() != reports.checkpoint() {
        return Err(invalid("recovery checkpoint was not preserved").into());
    }

    if reports.reports().len() != 2 {
        return Err(invalid("unexpected number of recovered reports").into());
    }

    Ok(observation)
}
