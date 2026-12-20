//! Bounded recovery of the maker's missing reports.

use pauli_planck::{ReportJournal, TcpSession};

use planck_wire::VenueMessage;

use crate::orders::WIRE_ID;

use crate::store::{LabResult, invalid, receive_report, require_ready};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplayObservation {
    pub retained_reports: usize,
    pub live_reports: usize,
}

/// Recover exactly the two reports intentionally absent
/// from the maker's durable journal.
///
/// No order or cancellation messages are transmitted.
pub fn recover_maker(
    session: &mut TcpSession<'_>,
    reports: &mut ReportJournal,
) -> LabResult<ReplayObservation> {
    if reports.reports().len() != 1 {
        return Err(invalid("recovery requires the original one-report maker prefix").into());
    }

    if reports.reports()[0].sequence != 1 {
        return Err(invalid("invalid maker prefix report sequence").into());
    }

    if !session.is_open()
        || session.idle_timeout_ms() != 0
        || session.venue_high_water() != WIRE_ID
        || session.checkpoint() != reports.checkpoint()
    {
        return Err(invalid("invalid recovered maker session").into());
    }

    // At minimum the missing execution must be part of
    // the retained report history advertised at login.
    if session.replay_complete() {
        return Err(invalid("venue did not advertise the expected missing execution").into());
    }

    let mut observation = ReplayObservation {
        retained_reports: 0,
        live_reports: 0,
    };

    for expected_sequence in [2_u64, 3_u64] {
        // The replay cursor indicates whether the next
        // message precedes the login's live boundary.
        let retained = !session.replay_complete();

        receive_report(session, reports)?;

        let report = reports
            .reports()
            .last()
            .ok_or_else(|| invalid("missing recovered report"))?;

        if report.sequence != expected_sequence {
            return Err(invalid("unexpected recovered report sequence").into());
        }

        match (expected_sequence, report.message) {
            (2, VenueMessage::Executed(_)) => {}

            (3, VenueMessage::Canceled(_)) => {}

            _ => {
                return Err(invalid("unexpected recovered report type").into());
            }
        }

        if retained {
            observation.retained_reports += 1;
        } else {
            observation.live_reports += 1;
        }
    }

    if reports.reports().len() != 3
        || observation.retained_reports == 0
        || observation.retained_reports + observation.live_reports != 2
    {
        return Err(invalid("incomplete maker report recovery").into());
    }

    require_ready(session, WIRE_ID)?;

    if session.checkpoint() != reports.checkpoint() {
        return Err(invalid("recovered venue and journal checkpoints disagree").into());
    }

    Ok(observation)
}
