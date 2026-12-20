//! Ownership and recovery of one fictional client's durable state.

use std::error::Error;
use std::fs;
use std::io;
use std::net::SocketAddr;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use pauli_planck::{
    CancelClaims, ClientIds, OrderRegistry, PaperClaims,
    PlanckError, ReportCheckpoint, ReportJournal, TcpSession,
};

use planck_wire::{LoginRejectReason, VenueMessage};

use super::orders::Role;

pub type LabResult<T> = Result<T, Box<dyn Error>>;

const CONNECT_LIMIT: Duration = Duration::from_secs(5);
const IO_TIMEOUT: Duration = Duration::from_secs(3);

pub struct ClientStore {
    pub ids: ClientIds,
    pub reports: ReportJournal,
    pub registry: OrderRegistry,
    pub submissions: PaperClaims,
    pub cancels: CancelClaims,
}

pub fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// A bounded retry is permitted only for an explicitly
/// refused login while Planck retires an old connection.
///
/// No order or cancellation transmission is retried.
pub fn connect<'a>(
    address: SocketAddr,
    ids: &'a ClientIds,
    prior: Option<&ReportCheckpoint>,
    token: u64,
) -> Result<TcpSession<'a>, PlanckError> {
    let deadline = Instant::now() + CONNECT_LIMIT;

    loop {
        let timeout = deadline
            .saturating_duration_since(Instant::now())
            .min(IO_TIMEOUT);

        if timeout.is_zero() {
            return Err(PlanckError::LoginRefused(
                LoginRejectReason::AlreadyLoggedIn,
            ));
        }

        match TcpSession::connect(
            address,
            ids,
            prior,
            token,
            timeout,
        ) {
            Err(PlanckError::LoginRefused(
                LoginRejectReason::AlreadyLoggedIn,
            )) => {
                let remaining = deadline
                    .saturating_duration_since(Instant::now());

                thread::sleep(
                    Duration::from_millis(25).min(remaining),
                );
            }

            result => return result,
        }
    }
}

pub fn require_ready(
    session: &TcpSession<'_>,
    expected_high_water: u64,
) -> LabResult<()> {
    if !session.is_open()
        || !session.replay_complete()
        || session.idle_timeout_ms() != 0
        || session.venue_high_water() != expected_high_water
    {
        return Err(invalid(
            "paper venue session is not in the required state",
        )
        .into());
    }

    Ok(())
}

impl ClientStore {
    /// Create journals only after an authenticated fresh
    /// login has established the actual venue epoch.
    pub fn create(
        root: &Path,
        role: Role,
        address: SocketAddr,
        token: u64,
    ) -> LabResult<Self> {
        let directory = root.join(role.directory());

        // Refuse an existing client directory. Never truncate
        // or silently replace earlier execution history.
        fs::create_dir(&directory)?;

        let ids = ClientIds::create(
            &directory.join("ids.journal"),
            role.scope(root)?,
            role.client_id(),
        )?;

        let checkpoint = {
            let mut session = connect(
                address,
                &ids,
                None,
                token,
            )?;

            require_ready(&session, 0)?;

            let checkpoint = session.checkpoint().clone();

            session.close();

            checkpoint
        };

        let reports = ReportJournal::create(
            &directory.join("reports.journal"),
            &ids,
            &checkpoint,
        )?;

        let registry = OrderRegistry::create(
            &directory.join("orders.journal"),
            &ids,
            &reports,
        )?;

        let submissions = PaperClaims::create(
            &directory.join("claims.journal"),
            &registry,
            &reports,
        )?;

        let cancels = CancelClaims::create(
            &directory.join("cancels.journal"),
            &submissions,
            &registry,
            &reports,
        )?;

        Ok(Self {
            ids,
            reports,
            registry,
            submissions,
            cancels,
        })
    }

    /// Reopen all journals in dependency order.
    ///
    /// This function never creates missing journals and never
    /// creates a new submission or cancellation claim.
    pub fn recover(
        root: &Path,
        role: Role,
    ) -> LabResult<Self> {
        let directory = root.join(role.directory());

        if !fs::symlink_metadata(&directory)?.is_dir() {
            return Err(invalid(
                "invalid recovered client directory",
            )
            .into());
        }

        for name in [
            "ids.journal",
            "reports.journal",
            "orders.journal",
            "claims.journal",
            "cancels.journal",
        ] {
            if !fs::symlink_metadata(
                directory.join(name),
            )?
            .is_file()
            {
                return Err(invalid(
                    "missing or invalid required client journal",
                )
                .into());
            }
        }

        let ids = ClientIds::recover(
            &directory.join("ids.journal"),
            role.scope(root)?,
            role.client_id(),
        )?;

        let reports = ReportJournal::recover(
            &directory.join("reports.journal"),
            &ids,
        )?;

        let registry = OrderRegistry::recover(
            &directory.join("orders.journal"),
            &ids,
            &reports,
        )?;

        let submissions = PaperClaims::recover(
            &directory.join("claims.journal"),
            &registry,
            &reports,
        )?;

        let cancels = CancelClaims::recover(
            &directory.join("cancels.journal"),
            &submissions,
            &registry,
            &reports,
        )?;

        Ok(Self {
            ids,
            reports,
            registry,
            submissions,
            cancels,
        })
    }

    pub fn messages(&self) -> Vec<VenueMessage> {
        self.reports
            .reports()
            .iter()
            .map(|report| report.message)
            .collect()
    }
}

/// Receive exactly one execution-related venue report.
///
/// Its durable journal append must succeed before the
/// experiment may advance to another execution action.
pub fn receive_report(
    session: &mut TcpSession<'_>,
    reports: &mut ReportJournal,
) -> LabResult<()> {
    let observed = session.receive(reports)?;

    if !observed.message.is_report() {
        return Err(invalid(
            "unexpected non-report message during execution",
        )
        .into());
    }

    let sequence = observed
        .persistence?
        .ok_or_else(|| {
            invalid("venue report was not durably appended")
        })?;

    let last = reports
        .reports()
        .last()
        .ok_or_else(|| {
            invalid("durable report journal is empty")
        })?;

    if last.sequence != sequence
        || last.message != observed.message
    {
        return Err(invalid(
            "durable report does not match the observation",
        )
        .into());
    }

    Ok(())
}
