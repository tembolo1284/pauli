"""Clock sources are injected. No machine identity, keys or exchange access."""
from pathlib import Path
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import coinbase_pilot_clock as clock


class MacClockTests(unittest.TestCase):
    def test_native_clock_selection(self):
        get = Mock(side_effect={8: 90, 4: 120}.__getitem__)
        fake = SimpleNamespace(time_ns=lambda: 1000, monotonic_ns=lambda: 91,
                               clock_gettime_ns=get, CLOCK_UPTIME_RAW=8,
                               CLOCK_MONOTONIC_RAW=4)
        with patch.object(clock.sys, "platform", "darwin"), patch.object(clock, "time", fake):
            self.assertEqual(clock.sample(), (1000, 90, 120, 91))
            del fake.CLOCK_UPTIME_RAW
            with self.assertRaises(AttributeError):
                clock.sample()

    def test_unsupported_platform_has_no_wall_time_fallback(self):
        with patch.object(clock.sys, "platform", "other"):
            with self.assertRaises(OSError):
                clock.sample()

    def observe(self, row):
        samples = iter([(0, 0, 0, 0), row])
        return clock.monitor(1, lambda: next(samples), lambda _: None, mac=True)

    def test_sleep_and_rollback_require_review(self):
        sec = 1_000_000_000
        for row in [(sec, 1, sec, 1), (sec, sec, -1, sec),
                    (1, sec, sec, sec), (sec, -1, sec, 0)]:
            report = self.observe(row)
            self.assertTrue(report["review_required"])
            self.assertFalse(report["live_authorization"])

    def test_threshold_and_label(self):
        sec = 1_000_000_000
        result = self.observe((sec, sec - clock.LIMIT, sec, sec))
        self.assertFalse(result["review_required"])
        self.assertEqual(result["awake_minus_monotonic_ms"], -100)
        self.assertTrue(self.observe((sec, sec - clock.LIMIT - 1, sec, sec))["review_required"])
