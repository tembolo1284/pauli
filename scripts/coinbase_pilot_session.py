"""Practice, local authorization and explicit send are separate invocations."""
import os
import re
import subprocess
import sys

import coinbase_pilot_wallet as wallet

TARGET = ["-p", "pauli-submit", "--features", "live-trading",
          "--example", "pilot_session"]
RUN_NAME = re.compile(r"run-[A-Za-z0-9_-]+")


def main(args):
    if not (sys.stdin.isatty() and sys.stdout.isatty()):
        raise ValueError("interactive terminal required")
    root = wallet.ROOT
    label = []
    run = None
    offset = None
    if args in (["practice"], ["practice-start"]):
        pass
    elif len(args) == 3 and args[:2] == ["practice-start", "--offset-bps"] and re.fullmatch(
            r"[1-9][0-9]?", args[2]):
        offset = int(args[2])
        if not 5 <= offset <= 50:
            raise ValueError("practice offset must be 5 to 50 whole basis points")
    elif len(args) == 2 and args[0] == "authorize-only" and re.fullmatch(
            r"[A-Za-z0-9._-]{1,64}", args[1]):
        label = args[1:]
    elif (len(args) == 2 and args[0] in ("practice-finish", "send-once")
          and RUN_NAME.fullmatch(args[1])):
        parent = wallet.dirs.location(root)
        run, _ = wallet.dirs.existing(root, parent / args[1], False)
        practice = args[0] == "practice-finish"
        required = "practice-handoff.json" if practice else "decision.json"
        forbidden = "decision.json" if practice else "practice-handoff.json"
        wallet.paths.regular(run / required)
        for name in (forbidden, "practice-resume.json", "practice.json",
                     "approved.json", "attempt.json"):
            if os.path.lexists(run / name):
                raise ValueError("occupied or mixed session. Preserve evidence and stop")
    else:
        raise ValueError("expected practice, practice-start [--offset-bps N], practice-finish RUN_NAME, "
                         "authorize-only LABEL or send-once RUN_NAME")

    wallet.paths.credentials(root)
    for name in ("claims", "locks"):
        directory = wallet.paths.directory(root / "artifacts/coinbase-live" / name)
        wallet.paths.require_ignored(root, directory)
    if run is None:
        wallet.cargo("build", TARGET)
        run = wallet.start() if offset is None else wallet.start(practice_offset_bps=offset)
    if not RUN_NAME.fullmatch(run.name):
        raise ValueError("invalid session name")
    wallet.paths.credentials(root)
    print(f"Session: {run.name}", flush=True)
    subprocess.run(
        ["cargo", "run", "--offline", "--locked", *TARGET, "--",
         args[0], run.name, *label],
        cwd=root, check=True,
    )

    # Only display the command after Rust has saved the decision and exited successfully.
    if args[0] == "authorize-only":
        print("A second confirmation can place a real BTC-USD buy.")
        print("The original deadline still applies. Never repeat a send.")
        print(f"python3 scripts/coinbase_pilot_session.py send-once {run.name}", flush=True)


if __name__ == "__main__":
    os.umask(0o077)
    try:
        main(sys.argv[1:])
    except (OSError, ValueError, subprocess.CalledProcessError, KeyboardInterrupt) as error:
        sys.exit(f"Session stopped: {error}. Preserve evidence. Never retry a send.")
