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

    pub(super) fn sample(&mut self, now: u64, elapsed: u64) -> Result<u64, SubmitError> {
        if now < self.last || elapsed < self.elapsed {
            return Err(failure("clock moved backwards"));
        }

        let used = (now - self.start).max(elapsed);

        if used >= self.expiry - self.start {
            return Err(failure("timing window exhausted"));
        }

        self.last = now;

        self.elapsed = elapsed;

        Ok(self.expiry - self.start - used)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earlier_deadline_wins() {
        let mut w = Window::new(100, 130).unwrap();

        assert_eq!(w.sample(105, 8).unwrap(), 22,);

        assert_eq!(w.sample(121, 9).unwrap(), 9,);

        assert!(w.sample(122, 30).is_err());

        assert!(w.sample(130, 12).is_err());
    }

    #[test]
    fn rejects_reversal_and_empty_windows() {
        assert!(Window::new(100, 100).is_err(),);

        let mut w = Window::new(100, 130).unwrap();

        w.sample(110, 10).unwrap();

        assert!(w.sample(109, 11).is_err());

        assert!(w.sample(111, 9).is_err());
    }
}
