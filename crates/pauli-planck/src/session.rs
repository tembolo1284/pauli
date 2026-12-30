//! Planck session identity and report replay.
//!
//! This module does not perform socket I/O.
//!
//! A report cursor advances only after a caller-provided
//! persistence operation reports success.

use std::num::{NonZeroU16, NonZeroU64};

use pauli_core::venue::ExecutionScope;

use planck_wire::{LoginAccepted, LoginRequest, VenueMessage};

use crate::{ClientIds, PlanckError, validate_scope};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportCheckpoint {
    scope: ExecutionScope,
    client_id: NonZeroU16,
    epoch: NonZeroU64,
    next_report: NonZeroU64,
}

impl ReportCheckpoint {
    /// Construct from validated, independently recovered
    /// checkpoint evidence.
    pub fn new(
        scope: ExecutionScope,
        client_id: NonZeroU16,
        epoch: NonZeroU64,
        next_report: NonZeroU64,
    ) -> Result<Self, PlanckError> {
        validate_scope(&scope)?;

        Ok(Self {
            scope,
            client_id,
            epoch,
            next_report,
        })
    }

    pub fn scope(&self) -> &ExecutionScope {
        &self.scope
    }

    pub fn client_id(&self) -> NonZeroU16 {
        self.client_id
    }

    pub fn epoch(&self) -> NonZeroU64 {
        self.epoch
    }

    pub fn next_report(&self) -> NonZeroU64 {
        self.next_report
    }

    /// Prepare a reconnect login using an explicitly supplied
    /// credential. The credential is not stored here.
    /// Low-level cursor-only helper; actual connections must use the
    /// durable identity floor through TcpSession or managed continuation.
    pub fn resume_request(&self, token: u64) -> LoginRequest {
        LoginRequest::resuming(
            u32::from(self.client_id.get()),
            token,
            self.epoch.get(),
            self.next_report.get(),
        )
    }
}

#[derive(Debug)]
pub struct ReportCursor {
    checkpoint: ReportCheckpoint,
    live_from: u64,
    blocked: bool,
}

impl ReportCursor {
    /// Validate a decoded login response against local identity,
    /// the durable client ID journal, and any recovered cursor.
    ///
    /// An epoch change is deliberately not handled automatically.
    pub fn from_login(
        ids: &ClientIds,
        prior: Option<&ReportCheckpoint>,
        login: LoginAccepted,
    ) -> Result<Self, PlanckError> {
        if login.session_id != ids.client_id().get() {
            return Err(PlanckError::IdentityMismatch);
        }

        let epoch =
            NonZeroU64::new(login.epoch).ok_or(PlanckError::InvalidState("zero venue epoch"))?;

        let next = NonZeroU64::new(login.next_report)
            .ok_or(PlanckError::InvalidState("zero report sequence"))?;

        if login.live_from < login.next_report {
            return Err(PlanckError::InvalidState("invalid replay boundary"));
        }

        ids.check_venue_high_water(login.last_client_order_id)?;

        match prior {
            Some(checkpoint) => {
                if checkpoint.scope() != ids.scope() || checkpoint.client_id() != ids.client_id() {
                    return Err(PlanckError::IdentityMismatch);
                }

                if checkpoint.epoch() != epoch {
                    return Err(PlanckError::EpochChanged {
                        expected: checkpoint.epoch().get(),
                        received: epoch.get(),
                    });
                }

                if checkpoint.next_report() != next {
                    return Err(PlanckError::ReplayGap {
                        expected: checkpoint.next_report().get(),
                        received: next.get(),
                    });
                }
            }
            None => {
                // A first login is usable only when there is
                // no local or venue history to reconstruct.
                if !ids.is_empty()
                    || login.last_client_order_id != 0
                    || login.next_report != 1
                    || login.live_from != 1
                {
                    return Err(PlanckError::InvalidState(
                        "session history exists without a checkpoint",
                    ));
                }
            }
        }

        if prior.is_none() {
            ids.observe_login(login)?;
        }
        let checkpoint = ReportCheckpoint::new(ids.scope().clone(), ids.client_id(), epoch, next)?;

        Ok(Self {
            checkpoint,
            live_from: login.live_from,
            blocked: false,
        })
    }

    pub fn checkpoint(&self) -> &ReportCheckpoint {
        &self.checkpoint
    }

    pub fn live_from(&self) -> u64 {
        self.live_from
    }

    pub fn is_blocked(&self) -> bool {
        self.blocked
    }

    /// Reaching the replay boundary is not authorization
    /// to submit another order.
    pub fn replay_complete(&self) -> bool {
        !self.blocked && self.checkpoint.next_report().get() >= self.live_from
    }

    /// Process one decoded venue message.
    ///
    /// The callback receives:
    ///
    /// - the checkpoint identifying this report;
    /// - the report itself;
    /// - the proposed next checkpoint.
    ///
    /// The future execution journal must persist the report
    /// and its cursor transition as one durable operation.
    ///
    /// Returns the assigned sequence for a report, or None
    /// for a control message.
    pub fn observe<F>(
        &mut self,
        message: VenueMessage,
        persist: F,
    ) -> Result<Option<u64>, PlanckError>
    where
        F: FnOnce(&ReportCheckpoint, &VenueMessage, &ReportCheckpoint) -> Result<(), PlanckError>,
    {
        if self.blocked {
            return Err(PlanckError::InvalidState("report cursor is blocked"));
        }

        match message {
            VenueMessage::Heartbeat => return Ok(None),

            VenueMessage::Logout => {
                self.blocked = true;
                return Ok(None);
            }

            VenueMessage::LoginAccepted(_) | VenueMessage::LoginRejected(_) => {
                self.blocked = true;

                return Err(PlanckError::InvalidState("unexpected login message"));
            }

            _ => {}
        }

        if !message.is_report() {
            self.blocked = true;

            return Err(PlanckError::InvalidState("unexpected non-report message"));
        }

        let sequence = self.checkpoint.next_report().get();

        self.blocked = true;

        let next = sequence
            .checked_add(1)
            .and_then(NonZeroU64::new)
            .ok_or(PlanckError::IdentifierExhausted)?;

        let candidate = ReportCheckpoint {
            scope: self.checkpoint.scope.clone(),
            client_id: self.checkpoint.client_id,
            epoch: self.checkpoint.epoch,
            next_report: next,
        };

        // If persistence fails, the cursor remains blocked
        // and the old checkpoint stays visible.
        persist(&self.checkpoint, &message, &candidate)?;

        self.checkpoint = candidate;
        self.blocked = false;

        Ok(Some(sequence))
    }
}
