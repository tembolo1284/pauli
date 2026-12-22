//! A prompt shares the draft's original expiry.
use super::Result;
use pauli_submit::now_millis;
use std::time::Instant;

pub struct Clock {
    timer: Instant,
    pub start: u64,
    last: u64,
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
        let start = now_millis()?;
        Ok(Self {
            timer,
            start,
            last: start,
        })
    }

    // Wall time, monotonic elapsed time, conservative remaining time.
    pub fn sample(&mut self, expiry: u64) -> Result<(u64, u64, u64)> {
        let now = now_millis()?;
        let elapsed = self.timer.elapsed().as_millis().try_into()?;
        let left = remaining(self.start, self.last, now, elapsed, expiry)?;
        self.last = now;
        Ok((now, elapsed, left))
    }
}
