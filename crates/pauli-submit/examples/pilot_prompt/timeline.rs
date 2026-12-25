//! Boot-relative milliseconds plus an independent UTC deadline.
use super::Result;
use serde::{Deserialize, Serialize};

#[path = "host.rs"]
mod host;

const TICK: u64 = 10;
const MAX_SKEW: u64 = 100;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub wall: u64,
    pub up: u64,
    pub boot: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub awake_ms: Option<u64>,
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
        host::sample()
    }

    pub fn since(&self, from: &Self) -> Result<u64> {
        if self.boot != from.boot {
            return Err("host boot session changed".into());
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
        match (from.awake_ms, self.awake_ms) {
            (None, None) => Ok(up),
            (Some(start), Some(end)) => {
                let awake = end
                    .checked_sub(start)
                    .ok_or("awake clock moved backwards")?;
                check_delta(up, awake)?;
                check_delta(wall, awake)?;
                Ok(up.max(awake))
            }
            _ => Err("missing or mismatched awake clock".into()),
        }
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
        // Keep the original 10 ms rounding reserve once on both platforms.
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

#[cfg(test)]
mod host_tests {
    use super::host::{boot_key, millis};

    #[test]
    fn boot_names_are_strict_and_platform_separated() {
        use sha2::{Digest, Sha256};
        let id = "a0b3c2f5-021e-473d-bbed-F2B00C546B0A";
        let linux = boot_key(&format!("{id}\n"), false).unwrap();
        assert_eq!(linux, format!("{:x}", Sha256::digest(id)));
        assert_ne!(linux, boot_key(id, true).unwrap());
        for bad in [
            "",
            "00000000-0000-0000-0000-000000000000",
            "a0b3c2f5_021e-473d-bbed-F2B00C546B0A",
            "g0b3c2f5-021e-473d-bbed-F2B00C546B0A",
            &format!("{id}\n\n"),
            &format!("{id} extra"),
        ] {
            assert!(boot_key(bad, true).is_err());
        }
    }

    #[test]
    fn checked_millisecond_conversion() {
        assert_eq!(millis(5, 999_999_999).unwrap(), 5999);
        for (s, ns) in [(-1, 0), (1, -1), (0, 1_000_000_000), (i64::MAX, 0)] {
            assert!(millis(s, ns).is_err());
        }
    }
}
