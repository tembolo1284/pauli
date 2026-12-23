//! Two terminal invocations. Only the original OfflineOnly review can resume.
use super::pilot_prompt::clock::Stamp;
use super::{Clock, PilotReview, Result, audit::Snapshot, dispatch, files, gate, session_timing};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::Path;

const HANDOFF: &str = "practice-handoff.json";
const RESUME: &str = "practice-resume.json";

fn absent(dir: &Path, names: &[&str]) -> Result<()> {
    for name in names {
        match dir.join(name).symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            _ => return Err(format!("occupied or inaccessible session file {name}").into()),
        }
    }
    Ok(())
}

pub fn exclude_practice(dir: &Path) -> Result<()> {
    absent(dir, &[HANDOFF, RESUME, "practice.json"])
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Handoff {
    mode: String,
    run: String,
    clock: Stamp,
    start_ms: u64,
    ready_ms: u64,
    deadline_ms: u64,
    setup_ms: u64,
    input_ms: u64,
    review_digest: String,
    rehearsal: Value,
    baseline: Value,
}

impl Handoff {
    fn check(&self, dir: &Path, now: u64) -> Result<(PilotReview, Snapshot)> {
        absent(
            dir,
            &[
                "approved.json",
                "decision.json",
                "attempt.json",
                "practice.json",
            ],
        )?;
        let start = self.start_ms;
        let opened = json!({"action":"practice-start","start_ms":start});
        if self.mode != "practice-start"
            || dir.file_name().and_then(|n| n.to_str()) != Some(&self.run)
            || files::load(dir, "opened.json")? != opened
            || !(start..=now).contains(&self.ready_ms)
            || now >= self.deadline_ms
        {
            return Err("wrong run, clock reversal or expired practice. Start fresh".into());
        }
        let path = dir.join("preview.json");
        if !path.symlink_metadata()?.is_file() {
            return Err("regular preview required".into());
        }
        let r = PilotReview::load(path, "BTC-USD", "25.00", start)?;
        r.validate(now)?;
        let before = gate::baseline(dir, &r, start)?;
        self.clock
            .verify(start, self.ready_ms, r.plan().expires_at_ms())?;
        let used = self
            .setup_ms
            .checked_add(self.input_ms)
            .ok_or("invalid timings")?;
        if self.deadline_ms != r.plan().expires_at_ms()
            || used > self.clock.used
            || self.review_digest != r.plan().digest()
            || self.baseline != serde_json::to_value(&before)?
        {
            return Err("practice preview, deadline or baseline changed".into());
        }
        gate::rehearsal(&r, &before, &self.rehearsal, start, self.ready_ms)?;
        Ok((r, before))
    }
}

pub fn prepare(dir: &Path, mut record: Value, clock: &mut Clock, expiry: u64) -> Result<()> {
    exclude_practice(dir)?;
    let stamp = clock.checkpoint(expiry)?;
    let now = stamp.last.wall;
    record["clock"] = serde_json::to_value(stamp)?;
    record["start_ms"] = json!(clock.start);
    record["ready_ms"] = json!(now);
    record["deadline_ms"] = json!(expiry);
    let h: Handoff = serde_json::from_value(record.clone())?;
    h.check(dir, now)?;
    files::save(dir, HANDOFF, &record)?;
    let left = clock.sample(h.deadline_ms)?.2;
    println!("Practice saved. {left} ms remaining. No approval or order.");
    println!(
        "python3 scripts/coinbase_pilot_session.py practice-finish {}",
        h.run
    );
    Ok(())
}

pub struct Resumed {
    handoff: Handoff,
    clock: Clock,
    gap: u64,
}

pub fn resume(dir: &Path, now: u64) -> Result<(Resumed, PilotReview, Snapshot, Value)> {
    let body = files::load(dir, HANDOFF)?;
    let h: Handoff = serde_json::from_value(body.clone())?;
    if now >= h.deadline_ms {
        return Err(format!(
            "practice expired after {} ms handoff. Start fresh",
            now.saturating_sub(h.ready_ms)
        )
        .into());
    }
    let (r, b) = h.check(dir, now)?;
    let (mut clock, gap) = Clock::restore(h.clock.clone(), h.start_ms, h.ready_ms, h.deadline_ms)?;
    let resumed = clock.sample(h.deadline_ms)?.0;
    let marker = json!({"handoff_sha256":files::hash(&body)?, "resumed_ms":resumed});
    files::save(dir, RESUME, &marker)?;
    Ok((
        Resumed {
            handoff: h,
            clock,
            gap,
        },
        r,
        b,
        marker,
    ))
}

pub fn finish(dir: &Path, claims: &Path, locks: &Path) -> Result<()> {
    let (session, r, b, marker) = resume(dir, pauli_submit::now_millis()?)?;
    let Resumed {
        handoff: h,
        mut clock,
        gap,
    } = session;
    let deadline = h.deadline_ms;
    let left = clock.sample(deadline)?.2;
    println!("PRACTICE ONLY. Handoff {gap} ms. Remaining {left} ms.");
    let second = dispatch::confirm(r.plan(), &b, &mut clock)?;
    let timing = session_timing(&r, &mut clock, claims, locks)?;
    if files::load(dir, RESUME)? != marker
        || files::hash(&files::load(dir, HANDOFF)?)? != marker["handoff_sha256"]
    {
        return Err("practice evidence changed".into());
    }
    h.check(dir, clock.sample(deadline)?.0)?;
    let left = clock.sample(deadline)?.2;
    let result = json!({
        "clock_version":2, "handoff_wall_ms":marker["resumed_ms"].as_u64().ok_or("missing time")? - h.ready_ms,
        "mode":"split-practice", "run":h.run, "review_digest":h.review_digest,
        "start_ms":h.start_ms, "deadline_ms":deadline, "setup_ms":h.setup_ms,
        "first_input_ms":h.input_ms, "handoff_ms":gap, "second_input_ms":second,
        "total_ms":r.plan().expires_at_ms() - h.start_ms - left, "remaining_ms":left,
        "timing":timing, "resume":marker, "live_authorization":false,
        "order_claim_created":false, "submission_requests":0, "cancellation_requests":0
    });
    files::save(dir, "practice.json", &result)?;
    println!("{result:#}\nSPLIT PRACTICE PASSED");
    Ok(())
}
