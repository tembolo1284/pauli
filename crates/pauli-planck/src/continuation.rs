//! One-symbol, one-shard managed paper recovery. Observation cannot send orders.
//! The caller supplies the digest directly from the trusted local Faraday runner.
use crate::{
    ClientIds, OrderRegistry, PlanckAdapter, PlanckError as E, ReportCheckpoint, ReportCursor,
    ReportJournal, SymbolBinding, framing::read_venue_message,
};
use pauli_core::venue::ExecutionEnvironment;
use pauli_submit::venue::{VenueClientOrderId, VenueOrder, VenueProduct};
use planck_wire::{CancelReason, VenueMessage as M};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    net::{SocketAddr, TcpStream},
    num::NonZeroU64,
    path::Path,
    time::Duration,
};

type Result<T> = std::result::Result<T, E>;
const CATALOG: &str = "78f311fff7437b5a56cfd4c6e2486036293f1593725cc7a4fdb7f39e7bb652c5";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resume {
    history: String,
    generation: u64,
    epoch: u64,
    resumed_history: String,
    resumed_generation: u64,
    resumed_epoch: NonZeroU64,
    endpoint: SocketAddr,
    catalog: String,
    checkpoint: String,
    pub open: bool,
    started_ns: u64,
    ready_ns: u64,
}

fn digest(path: &Path) -> Result<String> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(E::IdentityMismatch);
    }
    Ok(format!("{:x}", Sha256::digest(fs::read(path)?)))
}

fn require(ok: bool) -> Result<()> {
    ok.then_some(()).ok_or(E::IdentityMismatch)
}

/// Keep the observation socket alive until Planck stops. No send interface.
pub struct Observation {
    _socket: TcpStream,
}

impl Resume {
    pub fn validate(&self, history: &str, generation: u64, epoch: u64) -> Result<()> {
        require(
            history.len() == 32
                && history.bytes().any(|b| b != b'0')
                && history
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                && self.history == history
                && self.resumed_history == history
                && self.generation == generation
                && generation > 0
                && self.resumed_generation > generation
                && self.epoch == epoch
                && epoch != 0
                && self.resumed_epoch.get() != epoch
                && self.endpoint.ip().is_loopback()
                && self.endpoint.port() != 0
                && self.catalog == CATALOG
                && self.started_ns > 0
                && self.ready_ns >= self.started_ns,
        )
    }

    /// Before any settlement, recover the exact managed start observed during
    /// continuation. A valid older ID journal or a different epoch is not proof.
    pub fn verify_observed_floor(&self, ids: &ClientIds) -> Result<()> {
        self.validate(&self.history, self.generation, self.epoch)?;
        let floor = ids.following()?;
        require(
            ids.scope().environment() == ExecutionEnvironment::Paper
                && ids.scope().instance_id() == format!("managed-v1-{}", self.history)
                && floor.started
                && format!(
                    "{:016x}{:016x}",
                    floor.venue.history_high, floor.venue.history_low
                ) == self.resumed_history
                && floor.venue.generation == self.resumed_generation
                && floor.epoch == self.resumed_epoch.get(),
        )
    }

    fn counts(&self, prior: &ReportJournal) -> Result<(usize, usize)> {
        prior.ensure_healthy()?;
        let cp = prior.checkpoint();
        self.validate(&self.history, self.generation, cp.epoch().get())?;
        require(
            cp.scope().environment() == ExecutionEnvironment::Paper
                && cp.scope().instance_id() == format!("managed-v1-{}", self.history),
        )?;
        let total = match cp.client_id().get() {
            7 => 3,
            8 => 2,
            _ => return Err(E::IdentityMismatch),
        };
        let n = total - usize::from(total == 3 && self.open);
        require(prior.reports().len() == n)?;
        Ok((n, total))
    }

    /// Login with the original cursor. Quarantine the new epoch separately.
    /// The ordinary login must still return EpochChanged.
    pub fn observe(
        &self,
        dir: &Path,
        ids: &ClientIds,
        orders: &OrderRegistry,
        prior: &ReportJournal,
        token: u64,
    ) -> Result<Observation> {
        let (_, total) = self.counts(prior)?;
        orders.validate_reports(prior)?;
        let cp = prior.checkpoint();
        require(
            cp.scope() == ids.scope()
                && cp.client_id() == ids.client_id()
                && ids.high_water() == 1
                && orders.len() == 1
                && token != 0,
        )?;
        let floor = ids.following()?;
        require(
            floor.started
                && format!(
                    "{:016x}{:016x}",
                    floor.venue.history_high, floor.venue.history_low
                ) == self.history
                && ((floor.venue.generation == self.generation && floor.epoch == self.epoch)
                    || (floor.venue.generation == self.resumed_generation
                        && floor.epoch == self.resumed_epoch.get())),
        )?;
        let request = ids.login_request(Some(cp), token)?;
        let limit = Duration::from_secs(5);
        let mut stream = TcpStream::connect_timeout(&self.endpoint, limit)?;
        stream.set_read_timeout(Some(limit))?;
        stream.set_write_timeout(Some(limit))?;
        stream.write_all(&request.to_bytes())?;
        let login = match read_venue_message(&mut stream)? {
            M::LoginAccepted(login) => login,
            M::LoginRejected(rejection) => return Err(E::LoginRefused(rejection.reason)),
            _ => return Err(E::InvalidState("expected managed login")),
        };
        ids.observe_login(login)?;
        self.verify_observed_floor(ids)?;
        require(
            matches!(ReportCursor::from_login(ids,Some(cp),login),
            Err(E::EpochChanged{expected,received}) if expected==self.epoch && received==self.resumed_epoch.get())
                && login.last_client_order_id == 1
                && login.next_report == 1
                && login.live_from == total as u64 + 1
                && login.idle_timeout_ms == 0,
        )?;
        let first = ReportCheckpoint::new(
            cp.scope().clone(),
            cp.client_id(),
            self.resumed_epoch,
            NonZeroU64::MIN,
        )?;
        let mut cursor = ReportCursor::from_login(ids, Some(&first), login)?;
        let mut seen = ReportJournal::create(&dir.join("resume.reports"), ids, &first)?;
        let mut registry = OrderRegistry::create(&dir.join("resume.orders"), ids, &seen)?;
        let b = orders.get(1).ok_or(E::IdentityMismatch)?;
        let symbol = b.wire().symbol_id;
        let adapter = PlanckAdapter::new(
            ids.scope().clone(),
            vec![SymbolBinding::new(
                symbol,
                b.spec().clone(),
                b.spec_version(),
            )],
        )
        .map_err(|_| E::IdentityMismatch)?;
        let request = VenueOrder::new(
            ids.scope().clone(),
            b.order().clone(),
            b.spec().clone(),
            b.spec_version(),
            VenueProduct::PlanckSymbol(symbol),
            VenueClientOrderId::Planck(NonZeroU64::MIN),
            false,
        )
        .map_err(|_| E::IdentityMismatch)?;
        registry.register(ids, &seen, &adapter, &request)?;
        require(registry.get(1) == Some(b))?;
        for i in 0..total {
            let m = read_venue_message(&mut stream)?;
            let n = cursor.observe(m, |a, b, c| seen.append(a, b, c))?;
            require(n == Some(i as u64 + 1))?;
        }
        require(cursor.replay_complete())?;
        self.compare(prior, &seen)?;
        Ok(Observation { _socket: stream })
    }

    pub fn compare(&self, prior: &ReportJournal, seen: &ReportJournal) -> Result<()> {
        let (_, total) = self.counts(prior)?;
        seen.ensure_healthy()?;
        let cp = seen.checkpoint();
        require(
            cp.epoch() == self.resumed_epoch
                && cp.scope() == prior.checkpoint().scope()
                && cp.client_id() == prior.checkpoint().client_id(),
        )?;
        compare_reports(prior.reports(), seen.reports(), total)?;
        if self.open && total == 3 {
            let M::Canceled(c) = seen.reports()[2].message else {
                return Err(E::IdentityMismatch);
            };
            require((self.started_ns..=self.ready_ns).contains(&c.timestamp))?;
        }
        Ok(())
    }
}

fn compare_reports(
    prior: &[crate::RecordedReport],
    seen: &[crate::RecordedReport],
    total: usize,
) -> Result<()> {
    require(seen.len() == total && seen.starts_with(prior))?;
    if prior.len() != total {
        require(total == 3 && prior.len() == 2 && seen[2].sequence == 3)?;
        let M::Executed(f) = prior[1].message else {
            return Err(E::IdentityMismatch);
        };
        let M::Canceled(c) = seen[2].message else {
            return Err(E::IdentityMismatch);
        };
        require(
            c.reason == CancelReason::Disconnected
                && c.order_id == f.order_id
                && c.qty == 6000
                && c.qty == f.leaves
                && c.timestamp >= f.timestamp,
        )?;
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Audit {
    history: String,
    generation: u64,
    commands: u64,
    reports: u64,
    events: u64,
    trades: u64,
    resting: u64,
    command: String,
    state: String,
    report: String,
    market: String,
    clients: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    resume: Resume,
    before: Audit,
    after: Audit,
    appended: u64,
    files: std::collections::BTreeMap<String, String>,
}

impl Record {
    fn check(&self) -> Result<()> {
        let (a, b, r) = (&self.before, &self.after, &self.resume);
        let delta = u64::from(r.open);
        require(
            a.history == r.history
                && b.history == r.resumed_history
                && a.generation == r.generation
                && b.generation == r.resumed_generation
                && self.appended == 1
                && a.commands.checked_add(1) == Some(b.commands)
                && (a.reports, a.events, a.trades, a.resting) == (5 - delta, 3 - delta, 1, delta)
                && (b.reports, b.events, b.trades, b.resting) == (5, 3, 1, 0)
                && a.command != b.command
                && a.clients == b.clients
                && (a.state != b.state) == r.open
                && (a.report != b.report) == r.open
                && (a.market != b.market) == r.open,
        )
    }
}

fn one_appended_id_record(before: &[u8], after: &[u8]) -> bool {
    !before.is_empty()
        && before.ends_with(b"\n")
        && after.strip_prefix(before).is_some_and(|tail| {
            tail.len() > 1 && tail.ends_with(b"\n") && !tail[..tail.len() - 1].contains(&b'\n')
        })
}

/// Offline boundary. The digest comes from the parent process, never a sibling hash file.
pub fn verified(root: &Path, pin: &str) -> Result<Resume> {
    let bytes = fs::read(root.join("continuation.json"))?;
    require(format!("{:x}", Sha256::digest(&bytes)) == pin)?;
    let record: Record = serde_json::from_slice(&bytes)?;
    record.check()?;
    let r = &record.resume;
    r.validate(&r.history, r.generation, r.epoch)?;
    require(digest(&root.join("venue-journal/venue.checkpoint"))? == r.checkpoint)?;
    let check_file =
        |name: &str| require(record.files.get(name) == Some(&digest(&root.join(name))?));
    for name in [
        "case.json",
        "venue-journal/shard-00.journal",
        "before.audit",
        "after.audit",
        "verified.txt",
    ] {
        check_file(name)?;
    }
    for who in ["maker", "taker"] {
        for file in [
            "ids.journal",
            "reports.journal",
            "orders.journal",
            "claims.journal",
            "cancels.journal",
            "resume.reports",
            "resume.orders",
        ] {
            check_file(&format!("riskrt-state/{who}/{file}"))?;
        }
        let original = format!("identity-before/{who}.journal");
        check_file(&original)?;
        let before = fs::read(root.join(original))?;
        let after = fs::read(root.join(format!("riskrt-state/{who}/ids.journal")))?;
        require(one_appended_id_record(&before, &after))?;
    }
    Ok(record.resume)
}

#[cfg(test)]
mod tests;
