import os
from pathlib import Path
import signal
import socket
import struct
import sys
import tempfile
import unittest
from unittest.mock import Mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import planck_paper_crash as crash


def event(**changes):
    fields = {
        "length": 32,
        "kind": 0x40,
        "reserved1": 0,
        "symbol": 1,
        "side": 0,
        "reserved2": 0,
        "order_id": 16777216,
        "price": 10004,
        "quantity": 10,
        "timestamp": 100,
    }

    fields.update(changes)

    return struct.pack(
        "<QHHI", 1, 1, 0, 0
    ) + struct.pack(
        "<HBBHBBQiIQ", *fields.values()
    )


class MarketDataTests(unittest.TestCase):
    def test_valid_add(self):
        self.assertEqual(
            crash.resting_order_id(event()),
            16777216,
        )

    def test_heartbeat(self):
        self.assertIsNone(
            crash.resting_order_id(
                struct.pack("<QHHI", 1, 0, 0, 0)
            )
        )

    def test_wrong_fixture(self):
        for field, value in (
            ("kind", 0x42),
            ("symbol", 2),
            ("side", 1),
            ("price", 10005),
            ("quantity", 9),
            ("order_id", 0),
            ("timestamp", 0),
            ("reserved1", 1),
            ("reserved2", 1),
            ("length", 31),
        ):
            with self.subTest(field=field):
                with self.assertRaises(ValueError):
                    crash.resting_order_id(
                        event(**{field: value})
                    )

    def test_wrong_stream_sequence_or_count(self):
        for header in (
            (2, 1, 0, 0),
            (1, 1, 1, 0),
            (1, 1, 0, 1),
            (1, 2, 0, 0),
        ):
            with self.subTest(header=header):
                with self.assertRaises(ValueError):
                    crash.resting_order_id(
                        struct.pack("<QHHI", *header)
                        + event()[16:]
                    )

    def test_truncated_and_trailing_bytes(self):
        for packet in (
            b"",
            event()[:-1],
            event() + b"x",
        ):
            with self.assertRaises(ValueError):
                crash.resting_order_id(packet)


class BoundaryTests(unittest.TestCase):
    def test_marker_without_market_data_times_out(self):
        with tempfile.TemporaryDirectory() as directory:
            state = Path(directory)

            (state / "ready-to-kill").write_bytes(
                b"ready-to-kill\n"
            )

            (state / "crash-prefix.receipt").write_bytes(
                crash.PREFIX
            )

            process = Mock()
            process.poll.return_value = None

            with socket.socket(
                socket.AF_INET,
                socket.SOCK_DGRAM,
            ) as sink:
                sink.bind(("127.0.0.1", 0))

                with self.assertRaises(TimeoutError):
                    crash.wait_boundary(
                        process,
                        state,
                        sink,
                        timeout=0.01,
                    )

    def test_early_process_exit_is_rejected(self):
        process = Mock()
        process.poll.return_value = 0

        with tempfile.TemporaryDirectory() as directory:
            with socket.socket(
                socket.AF_INET,
                socket.SOCK_DGRAM,
            ) as sink:
                with self.assertRaises(RuntimeError):
                    crash.wait_boundary(
                        process,
                        Path(directory),
                        sink,
                    )

    @unittest.skipUnless(
        os.name == "posix",
        "requires SIGKILL",
    )
    def test_real_process_is_killed_only_after_boundary(self):
        with tempfile.TemporaryDirectory() as directory:
            run = Path(directory)
            binary = run / "fake-paper"

            binary.write_text(
                f"#!{sys.executable}\n"
                "import pathlib, sys, time\n"
                "sys.stdin.read()\n"
                "state = pathlib.Path(sys.argv[3])\n"
                "state.mkdir()\n"
                f"(state / 'crash-prefix.receipt').write_bytes("
                f"{crash.PREFIX!r})\n"
                "(state / 'ready-to-kill').write_bytes("
                "b'ready-to-kill\\n')\n"
                "time.sleep(60)\n",
                encoding="utf-8",
            )

            binary.chmod(0o700)

            with (
                socket.socket(
                    socket.AF_INET,
                    socket.SOCK_DGRAM,
                ) as sink,
                socket.socket(
                    socket.AF_INET,
                    socket.SOCK_DGRAM,
                ) as sender,
            ):
                sink.bind(("127.0.0.1", 0))

                sender.sendto(
                    event(),
                    sink.getsockname(),
                )

                exit_code, order_id = crash.park_and_kill(
                    binary,
                    "127.0.0.1:12345",
                    run,
                    (11, 12),
                    sink,
                )

            self.assertEqual(
                exit_code,
                -signal.SIGKILL,
            )

            self.assertEqual(
                order_id,
                16777216,
            )

            self.assertEqual(
                (
                    run / "pauli-state/venue-order-id"
                ).read_text(),
                "16777216\n",
            )


if __name__ == "__main__":
    unittest.main()
