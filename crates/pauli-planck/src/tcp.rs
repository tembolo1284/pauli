//! Supervised local paper TCP session.
//!
//! Supports login, heartbeats, durable report observation,
//! and one-send supervised paper order transmission.
//!
//! Cancellation transmission is not implemented here.

use std::io::Write;
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use pauli_core::venue::ExecutionEnvironment;

use planck_wire::{
    Heartbeat, LoginRequest, VenueMessage,
};

use crate::framing::read_venue_message;
use crate::paper_plan::unix_millis;
use crate::{
    ApprovedPaperPlan, ClientIds, OrderRegistry,
    PaperClaims, PaperWriteOutcome, PlanckError,
    ReportCheckpoint, ReportCursor, ReportJournal,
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

    /// Local transport disposition, not venue acceptance.
    pub outcome: PaperWriteOutcome,

    /// Preserved local error when applicable.
    pub transport_error: Option<PlanckError>,

    /// Independent result of saving the local outcome.
    pub persistence: Result<(), PlanckError>,
}

pub struct TcpSession<'a> {
    // Retain the identifier journal's cooperative lease.
    ids: &'a ClientIds,

    stream: Option<TcpStream>,
    cursor: ReportCursor,
    idle_timeout_ms: u16,
    venue_high_water: u64,
}

impl<'a> TcpSession<'a> {
    pub fn connect(
        address: SocketAddr,
        ids: &'a ClientIds,
        prior: Option<&ReportCheckpoint>,
        token: u64,
        timeout: Duration,
    ) -> Result<Self, PlanckError> {
        if !matches!(
            ids.scope().environment(),
            ExecutionEnvironment::Paper
        ) {
            return Err(PlanckError::InvalidScope);
        }

        if !address.ip().is_loopback() || address.port() == 0 {
            return Err(PlanckError::InvalidState(
                "only explicit local paper endpoints are supported",
            ));
        }

        if timeout.is_zero() || timeout > MAX_TIMEOUT {
            return Err(PlanckError::InvalidState(
                "invalid socket timeout",
            ));
        }

        ids.check_venue_high_water(0)?;

        let request = match prior {
            Some(checkpoint) => {
                if checkpoint.scope() != ids.scope()
                    || checkpoint.client_id() != ids.client_id()
                {
                    return Err(PlanckError::IdentityMismatch);
                }

                checkpoint.resume_request(token)
            }

            None => {
                if !ids.is_empty() {
                    return Err(PlanckError::InvalidState(
                        "existing client history requires recovery",
                    ));
                }

                LoginRequest::fresh(
                    u32::from(ids.client_id().get()),
                    token,
                )
            }
        };

        let mut stream =
            TcpStream::connect_timeout(&address, timeout)?;

        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;
        stream.set_nodelay(true)?;

        stream.write_all(&request.to_bytes())?;

        let login = match read_venue_message(&mut stream)? {
            VenueMessage::LoginAccepted(login) => login,

            VenueMessage::LoginRejected(rejection) => {
                return Err(PlanckError::LoginRefused(
                    rejection.reason,
                ));
            }

            _ => {
                return Err(PlanckError::InvalidState(
                    "expected a login response",
                ));
            }
        };

        let cursor =
            ReportCursor::from_login(ids, prior, login)?;

        Ok(Self {
            ids,
            stream: Some(stream),
            cursor,
            idle_timeout_ms: login.idle_timeout_ms,
            venue_high_water: login.last_client_order_id,
        })
    }

    pub fn checkpoint(&self) -> &ReportCheckpoint {
        self.cursor.checkpoint()
    }

    pub fn idle_timeout_ms(&self) -> u16 {
        self.idle_timeout_ms
    }

    /// High-water mark observed during login.
    pub fn venue_high_water(&self) -> u64 {
        self.venue_high_water
    }

    pub fn is_open(&self) -> bool {
        self.stream.is_some()
    }

    pub fn replay_complete(&self) -> bool {
        self.is_open()
            && self.cursor.replay_complete()
    }

    /// Submit one explicitly approved, registered paper order.
    ///
    /// Validation failures before durable claiming transmit
    /// nothing. Once the claim is durable, the ID remains
    /// consumed regardless of transport outcome.
    ///
    /// No automatic retry is performed.
    pub fn submit_paper(
        &mut self,
        registry: &OrderRegistry,
        reports: &ReportJournal,
        claims: &mut PaperClaims,
        approved: ApprovedPaperPlan,
    ) -> Result<PaperSubmissionResult, PlanckError> {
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

        if !matches!(
            self.ids.scope().environment(),
            ExecutionEnvironment::Paper
        ) {
            return Err(PlanckError::InvalidScope);
        }

        let wire_id = approved.wire_client_id();

        let binding = registry.get(wire_id).ok_or(
            PlanckError::InvalidState(
                "approved paper order is not registered",
            ),
        )?;

        let allocated = self.ids.lookup(binding.key())?
            .ok_or(PlanckError::InvalidState(
                "paper order allocation is missing",
            ))?;

        if allocated.get() != wire_id {
            return Err(PlanckError::IdentityMismatch);
        }

        let now_ms = unix_millis()?;

        // This synchronizes the one-send claim before
        // the transport can be invoked.
        let wire = claims.claim(
            registry,
            reports,
            &approved,
            self.venue_high_water,
            now_ms,
        )?;

        // Recheck expiration after potentially slow disk I/O.
        let final_check = unix_millis()
            .and_then(|now| approved.validate_at(now));

        let (outcome, transport_error) = match final_check {
            Err(error) => (
                PaperWriteOutcome::NotSent,
                Some(error),
            ),

            Ok(()) => match self.stream.as_mut() {
                Some(stream) => {
                    match stream.write_all(&wire.to_bytes()) {
                        Ok(()) => (
                            PaperWriteOutcome::WriteCompleted,
                            None,
                        ),

                        Err(error) => (
                            PaperWriteOutcome::Uncertain,
                            Some(PlanckError::Io(error)),
                        ),
                    }
                }

                None => (
                    PaperWriteOutcome::NotSent,
                    Some(PlanckError::InvalidState(
                        "paper session closed before write",
                    )),
                ),
            },
        };

        // Preserve the observed transport disposition even
        // if recording it subsequently fails.
        let persistence =
            claims.record_outcome(wire_id, outcome);

        if outcome != PaperWriteOutcome::WriteCompleted
            || persistence.is_err()
        {
            self.close();
        }

        Ok(PaperSubmissionResult {
            wire_client_id: wire_id,
            outcome,
            transport_error,
            persistence,
        })
    }

    /// Receive one decoded venue message and persist it
    /// before advancing the report cursor.
    pub fn receive(
        &mut self,
        journal: &mut ReportJournal,
    ) -> Result<ObservedMessage, PlanckError> {
        if let Err(error) = journal.ensure_healthy() {
            self.close();
            return Err(error);
        }

        if journal.checkpoint() != self.cursor.checkpoint() {
            self.close();

            return Err(PlanckError::IdentityMismatch);
        }

        let result = {
            let stream = self.stream.as_mut().ok_or(
                PlanckError::InvalidState("session is closed"),
            )?;

            read_venue_message(stream)
        };

        let message = match result {
            Ok(message) => message,

            Err(error) => {
                self.close();
                return Err(error);
            }
        };

        let persistence = self.cursor.observe(
            message,
            |current, report, candidate| {
                journal.append(current, report, candidate)
            },
        );

        if persistence.is_err()
            || self.cursor.is_blocked()
        {
            self.close();
        }

        Ok(ObservedMessage {
            message,
            persistence,
        })
    }

    /// Send one heartbeat without automatic retries.
    pub fn send_heartbeat(
        &mut self,
    ) -> Result<(), PlanckError> {
        let result = {
            let stream = self.stream.as_mut().ok_or(
                PlanckError::InvalidState("session is closed"),
            )?;

            stream.write_all(&Heartbeat {}.to_bytes())
        };

        if let Err(error) = result {
            self.close();

            return Err(error.into());
        }

        Ok(())
    }

    /// Drop the connection without transmitting another
    /// request. This is not proof of cancellation.
    pub fn close(&mut self) {
        self.stream = None;
    }
}
