//! Prompt input uses local elapsed time. Deadline checks span processes.
use super::Result;
use pauli_submit::now_millis;
use std::time::Instant;

#[path = "timeline.rs"]
#[allow(dead_code)]
pub(super) mod timeline;
use timeline::Point;
pub use timeline::Stamp;

pub struct Clock {
    timer: Instant,
    pub start: u64,
    last: u64,
    local_ms: u64,
    base: u64,
    process: Option<Point>,
    state: Option<Stamp>,
}

pub fn remaining(start: u64, last: u64, now: u64, elapsed: u64, expiry: u64) -> Result<u64> {
    if last < start || now < last {
        return Err("review clock moved backwards".into());
    }
    let used = (now - start).max(elapsed);
    expiry
        .checked_sub(start)
        .and_then(|window| window.checked_sub(used))
        .filter(|&left| left > 0)
        .ok_or_else(|| "review expired, discard this run".into())
}

impl Clock {
    pub fn begin() -> Result<Self> {
        let timer = Instant::now();
        let process = cfg!(any(target_os = "linux", target_os = "macos"))
            .then(Point::read)
            .transpose()?;
        let start = match &process {
            Some(p) => p.wall,
            None => now_millis()?,
        };
        Ok(Self {
            timer,
            start,
            last: start,
            local_ms: 0,
            base: 0,
            process,
            state: None,
        })
    }

    pub fn sample(&mut self, expiry: u64) -> Result<(u64, u64, u64)> {
        let point = self.process.as_ref().map(|_| Point::read()).transpose()?;
        let elapsed = u64::try_from(self.timer.elapsed().as_millis())?;
        if elapsed < self.local_ms {
            return Err("local timer moved backwards".into());
        }
        let now = match &point {
            Some(p) => p.wall,
            None => now_millis()?,
        };
        let floor = self.base.checked_add(elapsed).ok_or("elapsed overflow")?;
        let mut left = remaining(self.start, self.last, now, floor, expiry)?;
        if let (Some(first), Some(p)) = (&self.process, point) {
            timeline::check_delta(elapsed, p.since(first)?)?;
            let state = self.state.get_or_insert_with(|| Stamp {
                origin: first.clone(),
                last: first.clone(),
                used: 0,
                expiry,
            });
            if state.expiry != expiry {
                return Err("deadline changed".into());
            }
            left = state.advance(p, floor)?;
        }
        self.last = now;
        self.local_ms = elapsed;
        Ok((now, elapsed, left))
    }

    #[allow(dead_code)]
    pub fn checkpoint(&mut self, expiry: u64) -> Result<Stamp> {
        self.sample(expiry)?;
        self.state
            .clone()
            .ok_or_else(|| "session handoff requires a supported boot clock".into())
    }

    #[allow(dead_code)]
    pub fn restore(mut state: Stamp, start: u64, saved: u64, expiry: u64) -> Result<(Self, u64)> {
        state.verify(start, saved, expiry)?;
        let mut c = Self::begin()?;
        let p = c
            .process
            .as_ref()
            .ok_or("session handoff requires a supported boot clock")?;
        let gap = p.since(&state.last)?;
        state.advance(p.clone(), 0)?;
        c.start = start;
        c.base = state.used;
        c.state = Some(state);
        c.sample(expiry)?;
        Ok((c, gap))
    }
}
