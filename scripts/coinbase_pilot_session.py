"""Practice, local authorization and explicit send are separate invocations."""
import os
import re
import subprocess
import sys

import coinbase_pilot_wallet as wallet

TARGET = ["-p", "pauli-submit", "--features", "live-trading",
          "--example", "pilot_session"]


def main(args):
    if not (sys.stdin.isatty() and sys.stdout.isatty()):
        raise ValueError("interactive terminal required")
    root = wallet.ROOT
    if args == ["practice"]:
        label = []
    elif len(args) == 2 and args[0] == "authorize-only" and re.fullmatch(
            r"[A-Za-z0-9._-]{1,64}", args[1]):
        label = args[1:]
    elif len(args) == 2 and args[0] == "send-once" and re.fullmatch(
            r"run-[A-Za-z0-9_-]+", args[1]):
        label = []
        parent = wallet.dirs.location(root)
        run, _ = wallet.dirs.existing(root, parent / args[1], False)
        wallet.paths.regular(run / "decision.json")
        for name in ("approved.json", "attempt.json", "practice.json"):
            if os.path.lexists(run / name):
                raise ValueError("occupied run. Inspect original state and do not resend")
    else:
        raise ValueError("expected practice, authorize-only LABEL or send-once RUN_NAME")

    wallet.paths.credentials(root)
    for name in ("claims", "locks"):
        directory = wallet.paths.directory(root / "artifacts/coinbase-live" / name)
        wallet.paths.require_ignored(root, directory)
    if args[0] != "send-once":
        wallet.cargo("build", TARGET)
        run = wallet.start()
    wallet.paths.credentials(root)
    print(f"Session: {run.name}", flush=True)
    subprocess.run(
        ["cargo", "run", "--offline", "--locked", *TARGET, "--",
         args[0], run.name, *label],
        cwd=root, check=True,
    )


if __name__ == "__main__":
    os.umask(0o077)
    try:
        main(sys.argv[1:])
    except (OSError, ValueError, subprocess.CalledProcessError, KeyboardInterrupt) as error:
        sys.exit(f"Session stopped: {error}. Preserve evidence. Never retry a send.")
