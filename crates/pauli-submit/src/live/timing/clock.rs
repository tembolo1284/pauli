//! Check both clocks. A backward wall-clock step cannot add time.
use crate::{SubmitError, failure};

pub(super) struct Window {
    start: u64,
    expiry: u64,
    last: u64,
    elapsed: u64,
}

impl Window {
    pub(super) fn new(start: u64, expiry: u64) -> Result<Self, SubmitError> {
        if start >= expiry {
            return Err(failure("expired timing window"));
        }
        Ok(Self {
            start,
            expiry,
            last: start,
            elapsed: 0,
        })
    }

    pub(super) fn sample(
        &mut self,
        stage: &str,
        now: u64,
        elapsed: u64,
    ) -> Result<u64, SubmitError> {
        let wall_delta = i128::from(now) - i128::from(self.last);
        let elapsed_delta = i128::from(elapsed) - i128::from(self.elapsed);
        if wall_delta < 0 || elapsed_delta < 0 {
            return Err(failure(format!(
                "clock moved backwards at {stage}, wall_ms={} -> {now} ({wall_delta:+}), \
                 elapsed_ms={} -> {elapsed} ({elapsed_delta:+})",
                self.last, self.elapsed
            )));
        }
        let used = (now - self.start).max(elapsed);
        let budget = self.expiry - self.start;
        if used >= budget {
            return Err(failure(format!(
                "timing window exhausted at {stage}, used_ms={used}, window_ms={budget}"
            )));
        }
        self.last = now;
        self.elapsed = elapsed;
        Ok(budget - used)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earlier_deadline_wins() {
        let mut w = Window::new(100, 130).unwrap();
        assert_eq!(w.sample("setup", 105, 8).unwrap(), 22);
        assert_eq!(w.sample("round", 121, 9).unwrap(), 9);
        assert!(w.sample("round", 122, 30).is_err());
        assert!(w.sample("round", 130, 12).is_err());
    }

    #[test]
    fn distinguishes_wall_and_elapsed_regression() {
        assert!(Window::new(100, 100).is_err());
        let mut w = Window::new(100, 130).unwrap();
        w.sample("setup", 110, 10).unwrap();
        let wall = w.sample("venue round 1", 109, 11).unwrap_err().to_string();
        assert!(wall.contains("venue round 1"));
        assert!(wall.contains("wall_ms=110 -> 109 (-1)"));
        assert!(wall.contains("elapsed_ms=10 -> 11 (+1)"));
        let timer = w.sample("final admission", 111, 9).unwrap_err().to_string();
        assert!(timer.contains("final admission"));
        assert!(timer.contains("elapsed_ms=10 -> 9 (-1)"));
    }

    #[test]
    fn equal_samples_are_valid_and_both_regressions_are_reported() {
        let mut w = Window::new(100, 130).unwrap();
        assert_eq!(w.sample("setup", 102, 2).unwrap(), 28);
        assert_eq!(w.sample("round", 102, 2).unwrap(), 28);
        let err = w.sample("round", 99, 0).unwrap_err().to_string();
        assert!(err.contains("wall_ms=102 -> 99 (-3)"));
        assert!(err.contains("elapsed_ms=2 -> 0 (-2)"));
    }
}
