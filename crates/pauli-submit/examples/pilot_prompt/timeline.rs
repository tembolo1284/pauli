//! Linux boot-relative milliseconds plus an independent UTC deadline.
use super::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;

const TICK: u64 = 10;
const MAX_SKEW: u64 = 100;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub wall: u64,
    pub up: u64,
    pub boot: String,
}

pub fn uptime(text: &str) -> Result<u64> {
    let (sec, cs) = text
        .split_whitespace()
        .next()
        .and_then(|v| v.split_once('.'))
        .ok_or("missing Linux uptime")?;
    if cs.len() != 2 || !sec.bytes().chain(cs.bytes()).all(|b| b.is_ascii_digit()) {
        return Err("invalid Linux uptime".into());
    }
    let fraction = cs.parse::<u64>()? * TICK;
    sec.parse::<u64>()?
        .checked_mul(1000)
        .and_then(|v| v.checked_add(fraction))
        .ok_or_else(|| "uptime overflow".into())
}

impl Point {
    pub fn read() -> Result<Self> {
        if !cfg!(target_os = "linux") {
            return Err("session handoff requires Linux procfs".into());
        }
        let id = fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
        let id = id.trim();
        if id.len() != 36
            || !id.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }
            })
        {
            return Err("invalid Linux boot ID".into());
        }
        let boot = format!("{:x}", Sha256::digest(id));
        let up = uptime(&fs::read_to_string("/proc/uptime")?)?;
        Ok(Self {
            wall: pauli_submit::now_millis()?,
            up,
            boot,
        })
    }

    pub fn since(&self, from: &Self) -> Result<u64> {
        if self.boot != from.boot {
            return Err("Linux boot changed".into());
        }
        let wall = self
            .wall
            .checked_sub(from.wall)
            .ok_or("UTC moved backwards")?;
        let up = self
            .up
            .checked_sub(from.up)
            .ok_or("boot clock moved backwards")?;
        check_delta(wall, up)?;
        Ok(up)
    }
}

pub fn check_delta(a: u64, b: u64) -> Result<()> {
    if a.abs_diff(b) > MAX_SKEW {
        return Err(format!("clock divergence exceeds {MAX_SKEW} ms ({a} vs {b} ms)").into());
    }
    Ok(())
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stamp {
    pub origin: Point,
    pub last: Point,
    pub expiry: u64,
    pub used: u64,
}

impl Stamp {
    pub fn verify(&self, start: u64, saved: u64, expiry: u64) -> Result<()> {
        if self.origin.wall != start || self.last.wall != saved || self.expiry != expiry {
            return Err("clock does not match the original review".into());
        }
        let up = self.last.since(&self.origin)?;
        if self.used < (saved - start).max(up.saturating_add(TICK))
            || self.used >= expiry.saturating_sub(start)
        {
            return Err("inconsistent elapsed time or expired checkpoint".into());
        }
        check_delta(self.used, up)
    }

    pub fn advance(&mut self, now: Point, local_floor: u64) -> Result<u64> {
        now.since(&self.last)?;
        let up = now.since(&self.origin)?;
        // Reserve one procfs centisecond for truncation, once per review.
        let used = self
            .used
            .max(local_floor)
            .max(now.wall - self.origin.wall)
            .max(up.saturating_add(TICK));
        let left = self
            .expiry
            .saturating_sub(self.origin.wall)
            .saturating_sub(used);
        if left == 0 {
            return Err("review expired, discard this run".into());
        }
        self.last = now;
        self.used = used;
        Ok(left)
    }
}
