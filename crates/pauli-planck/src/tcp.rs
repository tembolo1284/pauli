//! Supervised local paper TCP session.
//!
//! Supports login, heartbeats, durable report observation,
//! one-send order submission and one-cancel transmission.

use std::io::Write;
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use pauli_core::venue::ExecutionEnvironment;

use planck_wire::{Following, Heartbeat, VenueMessage};

use crate::framing::read_venue_message;
use crate::paper_plan::unix_millis;
use crate::{
    ApprovedCancelPlan, ApprovedPaperPlan, CancelClaims, ClientIds, OrderRegistry, PaperClaims,
    PaperWriteOutcome, PlanckError, ReportCheckpoint, ReportCursor, ReportJournal,
};

const MAX_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug)]
pub struct ObservedMessage {
    pub message: VenueMessage,
    pub persistence: Result<Option<u64>, PlanckError>,
}

#[derive(Debug)]
pub struct PaperSubmissionResult {
    pub wire_client_id: u64,
    pub outcome: PaperWriteOutcome,
    pub transport_error: Option<PlanckError>,
    pub persistence: Result<(), PlanckError>,
}

#[derive(Debug)]
pub struct PaperCancelResult {
    pub wire_client_id: u64,
    pub venue_order_id: u64,
    pub outcome: PaperWriteOutcome,
    pub transport_error: Option<PlanckError>,
    pub persistence: Result<(), PlanckError>,
}

pub struct TcpSession<'a> {
    ids: &'a ClientIds,
    stream: Option<TcpStream>,
    cursor: ReportCursor,
    idle_timeout_ms: u16,
    venue_high_water: u64,
    following: Following,
}

impl<'a> TcpSession<'a> {
    pub fn connect(
        address: SocketAddr,
        ids: &'a ClientIds,
        prior: Option<&ReportCheckpoint>,
        token: u64,
        timeout: Duration,
    ) -> Result<Self, PlanckError> {
        if !matches!(ids.scope().environment(), ExecutionEnvironment::Paper) {
            return Err(PlanckError::InvalidScope);
        }

        if !address.ip().is_loopback() || address.port() == 0 {
            return Err(PlanckError::InvalidState(
                "only explicit local paper endpoints are supported",
            ));
        }

        if timeout.is_zero() || timeout > MAX_TIMEOUT {
            return Err(PlanckError::InvalidState("invalid socket timeout"));
        }

        ids.check_venue_high_water(0)?;

        if prior.is_none() && !ids.is_empty() {
            return Err(PlanckError::InvalidState(
                "existing client history requires recovery",
            ));
        }
        let request = ids.login_request(prior, token)?;

        let mut stream = TcpStream::connect_timeout(&address, timeout)?;

        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;
        stream.set_nodelay(true)?;

        stream.write_all(&request.to_bytes())?;

        let login = match read_venue_message(&mut stream)? {
            VenueMessage::LoginAccepted(login) => login,

            VenueMessage::LoginRejected(rejection) => {
                return Err(PlanckError::LoginRefused(rejection.reason));
            }

            _ => {
                return Err(PlanckError::InvalidState("expected a login response"));
            }
        };

        let following = ids.observe_login(login)?;
        let cursor = ReportCursor::from_login(ids, prior, login)?;

        Ok(Self {
            ids,
            stream: Some(stream),
            cursor,
            idle_timeout_ms: login.idle_timeout_ms,
            venue_high_water: login.last_client_order_id,
            following,
        })
    }

    pub fn checkpoint(&self) -> &ReportCheckpoint {
        self.cursor.checkpoint()
    }

    pub fn idle_timeout_ms(&self) -> u16 {
        self.idle_timeout_ms
    }

    pub fn venue_high_water(&self) -> u64 {
        self.venue_high_water
    }

    pub fn is_open(&self) -> bool {
        self.stream.is_some()
    }

    pub fn replay_complete(&self) -> bool {
        self.is_open()
            && self
                .ids
                .following()
                .is_ok_and(|floor| floor == self.following)
            && self.cursor.replay_complete()
    }

    pub fn submit_paper(
        &mut self,
        registry: &OrderRegistry,
        reports: &ReportJournal,
        claims: &mut PaperClaims,
        approved: ApprovedPaperPlan,
    ) -> Result<PaperSubmissionResult, PlanckError> {
        self.ensure_ready(reports)?;

        let wire_id = approved.wire_client_id();

        self.validate_mapping(registry, wire_id)?;

        let now_ms = unix_millis()?;

        let wire = claims.claim(registry, reports, &approved, self.venue_high_water, now_ms)?;

        let final_check = unix_millis().and_then(|now| approved.validate_at(now));

        let (outcome, transport_error) = self.write_claimed(&wire.to_bytes(), final_check);

        let persistence = claims.record_outcome(wire_id, outcome);

        self.finish_write(outcome, persistence.is_ok());

        Ok(PaperSubmissionResult {
            wire_client_id: wire_id,
            outcome,
            transport_error,
            persistence,
        })
    }

    /// Transmit one expressly approved cancellation.
    ///
    /// The exact accepted venue order ID is determined
    /// from durable, reconciled submission evidence.
    pub fn cancel_paper(
        &mut self,
        registry: &OrderRegistry,
        reports: &ReportJournal,
        submissions: &PaperClaims,
        cancels: &mut CancelClaims,
        approved: ApprovedCancelPlan,
    ) -> Result<PaperCancelResult, PlanckError> {
        self.ensure_ready(reports)?;

        let wire_id = approved.wire_client_id();
        let venue_id = approved.venue_order_id();

        self.validate_mapping(registry, wire_id)?;

        if self.venue_high_water > submissions.highest_claimed_id() {
            return Err(PlanckError::VenueClientIdAhead {
                local: submissions.highest_claimed_id(),
                venue: self.venue_high_water,
            });
        }

        let now_ms = unix_millis()?;

        // Synchronize the cancellation claim before the
        // transport can receive the exact CancelOrder bytes.
        let wire = cancels.claim(submissions, registry, reports, &approved, now_ms)?;

        let final_check = unix_millis().and_then(|now| approved.validate_at(now));

        let (outcome, transport_error) = self.write_claimed(&wire.to_bytes(), final_check);

        let persistence = cancels.record_outcome(venue_id, outcome);

        self.finish_write(outcome, persistence.is_ok());

        Ok(PaperCancelResult {
            wire_client_id: wire_id,
            venue_order_id: venue_id,
            outcome,
            transport_error,
            persistence,
        })
    }

    pub fn receive(&mut self, journal: &mut ReportJournal) -> Result<ObservedMessage, PlanckError> {
        self.ensure_current_venue()?;
        if let Err(error) = journal.ensure_healthy() {
            self.close();
            return Err(error);
        }

        if journal.checkpoint() != self.cursor.checkpoint() {
            self.close();

            return Err(PlanckError::IdentityMismatch);
        }

        let result = {
            let stream = self
                .stream
                .as_mut()
                .ok_or(PlanckError::InvalidState("session is closed"))?;

            read_venue_message(stream)
        };

        let message = match result {
            Ok(message) => message,

            Err(error) => {
                self.close();
                return Err(error);
            }
        };

        let persistence = self.cursor.observe(message, |current, report, candidate| {
            journal.append(current, report, candidate)
        });

        if persistence.is_err() || self.cursor.is_blocked() {
            self.close();
        }

        Ok(ObservedMessage {
            message,
            persistence,
        })
    }

    pub fn send_heartbeat(&mut self) -> Result<(), PlanckError> {
        self.ensure_current_venue()?;
        let result = {
            let stream = self
                .stream
                .as_mut()
                .ok_or(PlanckError::InvalidState("session is closed"))?;

            stream.write_all(&Heartbeat {}.to_bytes())
        };

        if let Err(error) = result {
            self.close();

            return Err(error.into());
        }

        Ok(())
    }

    pub fn close(&mut self) {
        self.stream = None;
    }

    fn ensure_current_venue(&mut self) -> Result<(), PlanckError> {
        match self.ids.following() {
            Ok(floor) if floor == self.following => Ok(()),
            _ => {
                self.close();
                Err(PlanckError::InvalidState(
                    "session no longer follows durable venue floor",
                ))
            }
        }
    }

    fn ensure_ready(&mut self, reports: &ReportJournal) -> Result<(), PlanckError> {
        self.ensure_current_venue()?;
        if !self.replay_complete() {
            return Err(PlanckError::InvalidState(
                "paper session replay is not complete",
            ));
        }

        reports.ensure_healthy()?;

        if reports.checkpoint() != self.cursor.checkpoint() {
            self.close();

            return Err(PlanckError::IdentityMismatch);
        }

        if !matches!(self.ids.scope().environment(), ExecutionEnvironment::Paper) {
            return Err(PlanckError::InvalidScope);
        }

        Ok(())
    }

    fn validate_mapping(&self, registry: &OrderRegistry, wire_id: u64) -> Result<(), PlanckError> {
        let binding = registry.get(wire_id).ok_or(PlanckError::InvalidState(
            "approved paper order is not registered",
        ))?;

        let allocated = self
            .ids
            .lookup(binding.key())?
            .ok_or(PlanckError::InvalidState(
                "paper order allocation is missing",
            ))?;

        if allocated.get() != wire_id {
            return Err(PlanckError::IdentityMismatch);
        }

        Ok(())
    }

    /// Private shared transport path.
    ///
    /// Callers must have already persisted the corresponding
    /// exact durable claim.
    fn write_claimed(
        &mut self,
        bytes: &[u8],
        final_check: Result<(), PlanckError>,
    ) -> (PaperWriteOutcome, Option<PlanckError>) {
        if let Err(error) = final_check {
            return (PaperWriteOutcome::NotSent, Some(error));
        }

        let Some(stream) = self.stream.as_mut() else {
            return (
                PaperWriteOutcome::NotSent,
                Some(PlanckError::InvalidState(
                    "paper session closed before write",
                )),
            );
        };

        match stream.write_all(bytes) {
            Ok(()) => (PaperWriteOutcome::WriteCompleted, None),

            Err(error) => (PaperWriteOutcome::Uncertain, Some(PlanckError::Io(error))),
        }
    }

    fn finish_write(&mut self, outcome: PaperWriteOutcome, persisted: bool) {
        if outcome != PaperWriteOutcome::WriteCompleted || !persisted {
            self.close();
        }
    }
}
