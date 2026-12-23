"""Observe local Linux clocks. No network, credentials or clock changes."""
import argparse
import json
import time

LIMIT = 100_000_000
NAMES = ("wall", "monotonic", "boot")


def sample():
    return (time.time_ns(), time.monotonic_ns(),
            time.clock_gettime_ns(time.CLOCK_BOOTTIME),
            time.clock_gettime_ns(time.CLOCK_MONOTONIC_RAW))


def monitor(seconds, read=sample, sleep=time.sleep):
    first = last = read()
    count = 1
    largest_step = largest_gap = largest_skew = 0
    reversals = set()
    while True:
        sleep(0.01)
        now = read()
        count += 1
        step = [a - b for a, b in zip(now, last)]
        elapsed = [a - b for a, b in zip(now, first)]
        for name, delta in zip(NAMES, step):
            if delta < 0:
                reversals.add(name)
        largest_gap = max(largest_gap, step[1])
        largest_step = max(largest_step, max(step[:3]) - min(step[:3]))
        largest_skew = max(largest_skew, max(elapsed[:3]) - min(elapsed[:3]))
        last = now
        if reversals or elapsed[1] >= seconds * 1_000_000_000:
            break

    review = bool(reversals or max(largest_step, largest_skew) > LIMIT)
    return {
        "mode": "local-clock-observation",
        "samples": count,
        "duration_ms": elapsed[1] / 1e6,
        "largest_sample_gap_ms": largest_gap / 1e6,
        "max_step_difference_ms": largest_step / 1e6,
        "max_elapsed_difference_ms": largest_skew / 1e6,
        "monotonic_minus_raw_ms": (elapsed[1] - elapsed[3]) / 1e6,
        "reversals": sorted(reversals),
        "review_required": review,
        "live_authorization": False,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seconds", type=int, default=120)
    args = parser.parse_args()
    if not 1 <= args.seconds <= 3600:
        parser.error("choose 1 to 3600 seconds")
    try:
        report = monitor(args.seconds)
    except (AttributeError, OSError, ValueError):
        parser.exit(2, "Required Linux clocks unavailable. Observation inconclusive.\n")
    print(json.dumps(report, indent=2))
    return 3 if report["review_required"] else 0


if __name__ == "__main__":
    raise SystemExit(main())
