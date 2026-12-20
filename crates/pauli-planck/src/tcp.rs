//! Supervised local paper TCP session.
//!
//! Supports login, heartbeats, and durable report observation.
//! Does not expose order submission or cancellation transmission.

use std::io::Write;
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

use pauli_core::venue::ExecutionEnvironment;

use planck_wire::{Heartbeat, LoginRequest, VenueMessage};

use crate::framing::read_venue_message;
use crate::{ClientIds, PlanckError, ReportCheckpoint, ReportCursor, ReportJournal};

const MAX_TIMEOUT: Duration = Duration::from_secs(30);

/// An observed message is retained even when the corresponding
/// persistence operation fails.
#[derive(Debug)]
pub struct ObservedMessage {
    pub message: VenueMessage,
    pub persistence: Result<Option<u64>, PlanckError>,
}

pub struct TcpSession<'a> {
    // Retain the borrow, and therefore the identifier journal's
    // cooperative writer lease, throughout this session.
    _ids: &'a ClientIds,
    stream: Option<TcpStream>,
    cursor: ReportCursor,
    idle_timeout_ms: u16,
}

impl<'a> TcpSession<'a> {
    /// Connect explicitly to a local paper venue.
    ///
    /// The timeout applies to connection establishment and
    /// individual blocking socket operations.
    ///
    /// No credentials are printed or retained by this object.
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

        let request = match prior {
            Some(checkpoint) => {
                if checkpoint.scope() != ids.scope() || checkpoint.client_id() != ids.client_id() {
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

                LoginRequest::fresh(u32::from(ids.client_id().get()), token)
            }
        };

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

        let cursor = ReportCursor::from_login(ids, prior, login)?;

        Ok(Self {
            _ids: ids,
            stream: Some(stream),
            cursor,
            idle_timeout_ms: login.idle_timeout_ms,
        })
    }

    /// Local cursor, not independent proof of venue state.
    pub fn checkpoint(&self) -> &ReportCheckpoint {
        self.cursor.checkpoint()
    }

    pub fn idle_timeout_ms(&self) -> u16 {
        self.idle_timeout_ms
    }

    /// A retained socket is not a guarantee of remote liveness.
    pub fn is_open(&self) -> bool {
        self.stream.is_some()
    }

    pub fn replay_complete(&self) -> bool {
        self.is_open() && self.cursor.replay_complete()
    }

    /// Read exactly one message and durably persist it when it
    /// is an execution report.
    ///
    /// A decoded observation is returned even if persistence
    /// fails. In that case the session is closed.
    pub fn receive(&mut self, journal: &mut ReportJournal) -> Result<ObservedMessage, PlanckError> {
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

    /// Send one heartbeat.
    ///
    /// There is no background scheduler or automatic retry.
    pub fn send_heartbeat(&mut self) -> Result<(), PlanckError> {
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

    /// Drop the connection without sending another request.
    ///
    /// Planck may cancel resting orders when a session drops.
    /// Disconnecting is never proof of terminal cancellation.
    pub fn close(&mut self) {
        self.stream = None;
    }
}
