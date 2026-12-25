//! Offline clock and guard regressions. No keys, network or live state.
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[allow(dead_code)]
#[path = "../examples/pilot_prompt/clock.rs"]
mod clock;
use clock::timeline::{Point, Stamp, uptime};

fn point(wall: u64, up: u64) -> Point {
    Point {
        wall: 1000 + wall,
        up: 100_000 + up,
        boot: "boot-a".into(),
        awake_ms: None,
    }
}

fn review() -> Stamp {
    Stamp {
        origin: point(0, 0),
        last: point(0, 0),
        expiry: 31_000,
        used: 0,
    }
}

#[test]
fn parses_linux_centiseconds_without_floats() {
    assert_eq!(uptime("123.04 500.00\n").unwrap(), 123_040);
    for bad in [
        "",
        "1",
        "-1.10",
        "0.1",
        "0.123",
        "x.99",
        "18446744073709552.00",
    ] {
        assert!(uptime(bad).is_err());
    }
}

#[test]
fn one_window_and_one_rounding_reserve() -> Result<()> {
    let mut s = review();
    assert_eq!(s.advance(point(5000, 5000), 5000)?, 24_990);
    let mut restored: Stamp = serde_json::from_slice(&serde_json::to_vec(&s)?)?;
    restored.verify(1000, 6000, 31_000)?;
    for _ in 0..3 {
        assert_eq!(restored.advance(point(12_000, 12_000), 0)?, 17_990);
    }
    assert_eq!(restored.advance(point(12_010, 12_010), 12_050)?, 17_950);
    assert_eq!(restored.advance(point(12_020, 12_020), 12_050)?, 17_950);
    Ok(())
}

#[test]
fn detects_hidden_steps_even_with_positive_handoff_time() {
    for delta in [-1248, -961, -101, 101, 1248] {
        let mut s = review();
        s.advance(point(5000, 5000), 5000).unwrap();
        let wall = (12_000_i64 + delta) as u64;
        let err = s.advance(point(wall, 12_000), 0).unwrap_err();
        assert!(err.to_string().contains("divergence"));
    }
}

#[test]
fn checks_the_last_interval_and_the_whole_review() -> Result<()> {
    let mut s = review();
    s.advance(point(1100, 1000), 1000)?;
    assert!(s.advance(point(2101, 2000), 2000).is_err());
    assert!(s.advance(point(1999, 2000), 2000).is_err());
    assert!(s.advance(point(1099, 1000), 1000).is_err());
    assert!(s.advance(point(1100, 990), 1000).is_err());
    Ok(())
}

#[test]
fn any_deadline_can_stop_the_review() {
    assert!(review().advance(point(30_000, 29_950), 29_950).is_err());
    assert!(review().advance(point(29_940, 29_990), 29_940).is_err());
    assert!(review().advance(point(29_950, 29_950), 30_000).is_err());
}

#[test]
fn checkpoint_rejects_rebinding_and_undercounting() -> Result<()> {
    let mut s = review();
    s.advance(point(5000, 5000), 5000)?;
    assert!(s.verify(1001, 6000, 31_000).is_err());
    assert!(s.verify(1000, 6001, 31_000).is_err());
    assert!(s.verify(1000, 6000, 31_001).is_err());
    s.used = 5000;
    assert!(s.verify(1000, 6000, 31_000).is_err());
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn restore_checks_kernel_identity_and_pins_expiry() -> Result<()> {
    let mut c = clock::Clock::begin()?;
    let t = c.start;
    let end = t + 30_000;
    let mut stamp = c.checkpoint(end)?;
    let saved = stamp.last.wall;
    let (mut resumed, _) = clock::Clock::restore(stamp.clone(), t, saved, end)?;
    assert!(resumed.sample(end)?.2 <= 30_000 - stamp.used);
    assert!(resumed.sample(end + 1).is_err());
    stamp.origin.boot = "other".into();
    stamp.last.boot = "other".into();
    assert!(clock::Clock::restore(stamp, t, saved, end).is_err());
    Ok(())
}

#[cfg(feature = "live-trading")]
#[allow(dead_code)]
#[path = "support/pilot_budget.rs"]
mod support;

#[cfg(feature = "live-trading")]
#[test]
fn veto_precedes_live_state_and_credentials() {
    use pauli_submit::{live::execute_budgeted_live_once_guarded, now_millis, plan::PlanMode};
    let s = support::Scratch::new();
    let t = now_millis().unwrap();
    let plan = support::draft(
        &s,
        PlanMode::SupervisedLive,
        t,
        &support::fresh_fixture(t - 100),
    );
    let approval = support::approve(plan, "25.00", t);
    let e = execute_budgeted_live_once_guarded(
        approval,
        s.0.join("absent.env"),
        s.claims(),
        s.locks(),
        || Err("test veto".into()),
        |_| panic!("unexpected claim"),
    )
    .unwrap_err();
    assert_eq!(e.to_string(), "test veto");
    assert!(!s.claims().exists() && !s.locks().exists());
}

fn mac_point(delta: u64, awake_delta: u64) -> Point {
    Point {
        awake_ms: Some(80_000 + awake_delta),
        ..point(delta, delta)
    }
}

#[test]
fn mac_sleep_during_split_review_consumes_time_and_stops_resume() {
    let mut s = review();
    s.origin = mac_point(0, 0);
    s.last = s.origin.clone();
    assert_eq!(s.advance(mac_point(4000, 4000), 0).unwrap(), 25_990);
    let mut saved: Stamp = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    saved.verify(1000, 5000, 31_000).unwrap();
    assert!(saved.advance(mac_point(5500, 4200), 0).is_err());
    assert!(saved.advance(mac_point(4001, 3999), 0).is_err());
    assert!(saved.advance(point(4001, 4001), 0).is_err());
    assert_eq!(saved.last.wall, 5000);
    assert!(saved.advance(mac_point(30_000, 30_000), 0).is_err());
}

#[test]
fn mac_sleep_small_steps_cannot_accumulate_or_extend_deadline() {
    let mut s = review();
    s.origin = mac_point(0, 0);
    s.last = s.origin.clone();
    assert_eq!(s.advance(mac_point(1000, 940), 0).unwrap(), 28_990);
    assert!(s.advance(mac_point(2000, 1880), 0).is_err());
    assert!(mac_point(1100, 1000).since(&mac_point(0, 0)).is_ok());
    assert!(mac_point(1101, 1000).since(&mac_point(0, 0)).is_err());
}

#[test]
fn linux_stamp_encoding_stays_compatible() {
    let raw = r#"{"wall":1000,"up":100000,"boot":"boot-a"}"#;
    let p: Point = serde_json::from_str(raw).unwrap();
    assert_eq!(serde_json::to_string(&p).unwrap(), raw);
    assert!(mac_point(0, 0).since(&p).is_err());
}

#[cfg(target_os = "macos")]
#[test]
fn native_macos_has_both_clocks_and_same_kernel_session() {
    let a = Point::read().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(25));
    let b = Point::read().unwrap();
    assert!(a.awake_ms.is_some() && b.awake_ms > a.awake_ms);
    assert!(b.up > a.up);
    assert_eq!(a.boot.len(), 64);
    assert!(b.since(&a).unwrap() > 0);
}
