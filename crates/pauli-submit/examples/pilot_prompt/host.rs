//! A boot-scoped clock. Never synthesize uptime from the wall clock.
use super::{Point, Result};
use sha2::{Digest, Sha256};

pub(super) fn boot_key(raw: &str, mac: bool) -> Result<String> {
    let id = raw.strip_suffix('\n').unwrap_or(raw);
    if id.len() != 36
        || id == "00000000-0000-0000-0000-000000000000"
        || !id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    {
        return Err("invalid boot session identifier".into());
    }
    // Preserve the Linux on-disk identity exactly. Separate the Darwin namespace.
    let mut hash = Sha256::new();
    if mac {
        hash.update(b"macos:kern.bootsessionuuid:");
    }
    hash.update(id.as_bytes());
    Ok(format!("{:x}", hash.finalize()))
}

#[cfg(target_os = "linux")]
pub(super) fn sample() -> Result<Point> {
    use std::fs;
    let boot = boot_key(
        &fs::read_to_string("/proc/sys/kernel/random/boot_id")?,
        false,
    )?;
    let up = super::uptime(&fs::read_to_string("/proc/uptime")?)?;
    Ok(Point {
        wall: pauli_submit::now_millis()?,
        up,
        boot,
        awake_ms: None,
    })
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn millis(seconds: i64, nanos: i64) -> Result<u64> {
    if !(0..1_000_000_000).contains(&nanos) {
        return Err("invalid clock nanoseconds".into());
    }
    let fraction = u64::try_from(nanos)? / 1_000_000;
    u64::try_from(seconds)?
        .checked_mul(1_000)
        .and_then(|s| s.checked_add(fraction))
        .ok_or_else(|| "boot clock overflow".into())
}

#[cfg(target_os = "macos")]
fn mac_boot() -> Result<String> {
    // A process cannot outlive its kernel boot. Each new process checks its own
    // session once, outside the repeated deadline checks before transport.
    static BOOT: std::sync::OnceLock<std::result::Result<String, String>> =
        std::sync::OnceLock::new();
    fn read() -> Result<String> {
        let reply = std::process::Command::new("/usr/sbin/sysctl")
            .env_clear()
            .args(["-n", "kern.bootsessionuuid"])
            .output()?;
        if !reply.status.success() || !reply.stderr.is_empty() {
            return Err("macOS boot session unavailable".into());
        }
        boot_key(std::str::from_utf8(&reply.stdout)?, true)
    }
    BOOT.get_or_init(|| read().map_err(|e| e.to_string()))
        .clone()
        .map_err(Into::into)
}

#[cfg(target_os = "macos")]
pub(super) fn sample() -> Result<Point> {
    use nix::{
        libc,
        time::{ClockId, clock_gettime},
    };

    fn read(id: libc::clockid_t) -> Result<u64> {
        let t = clock_gettime(ClockId::from_raw(id))?;
        millis(t.tv_sec(), t.tv_nsec())
    }

    let boot = mac_boot()?;
    // Apple CLOCK_MONOTONIC_RAW advances during sleep. CLOCK_UPTIME_RAW
    // pauses, so comparing both catches sleep even between two processes.
    let up = read(libc::CLOCK_MONOTONIC_RAW)?;
    let awake_ms = Some(read(libc::CLOCK_UPTIME_RAW)?);
    Ok(Point {
        wall: pauli_submit::now_millis()?,
        up,
        boot,
        awake_ms,
    })
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) fn sample() -> Result<Point> {
    Err("no supported boot clock for this session".into())
}
