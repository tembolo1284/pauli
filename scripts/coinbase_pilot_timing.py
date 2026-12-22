"""Time one BTC-USD View-only validation sequence."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

import pilot_posttrade_paths as paths
from pilot_posttrade_manifest import write_new
from pilot_practice_report import validate, validate_practice


def run(root, practice=False):
    if practice and not (sys.stdin.isatty() and sys.stderr.isatty()):
        raise ValueError("practice requires an interactive terminal")
    kind = "practice" if practice else "timing"
    flag = "--practice-only" if practice else "--measure-only"
    env = paths.credentials(root)
    artifacts = paths.directory(root / "artifacts")
    for name in ("claims", "locks"):
        paths.require_ignored(root, paths.directory(artifacts / "coinbase-live" / name))
    output = artifacts / f"coinbase-pilot-{kind}"
    paths.require_ignored(root, output)
    output.mkdir(mode=0o700, exist_ok=True)
    folder = Path(tempfile.mkdtemp(prefix="run-", dir=paths.directory(output)))
    print(f"{kind.title()} directory: {folder}", flush=True)
    preview = folder / "preview.json"
    market = ["-p", "pauli-intent", "--example", "market_preview"]
    timing = ["-p", "pauli-submit", "--features", "live-trading",
              "--example", f"pilot_{kind}"]

    def cargo(action, args, *extra, capture=False):
        return subprocess.run(
            ["cargo", action, "--offline", "--locked", *args, *extra],
            cwd=root, check=True, text=True,
            stdout=subprocess.PIPE if capture else None,
        )

    cargo("build", market)
    cargo("build", timing)
    paths.credentials(root)
    cargo("run", market, "--", str(env), "BTC-USD", "--budget-usd",
          "25.00", str(preview), capture=True)
    record = json.loads(paths.regular(preview).read_text())["record"]
    paths.credentials(root)
    result = cargo("run", timing, "--", flag, str(preview), capture=True)
    report = json.loads(result.stdout)
    check = validate_practice if practice else validate
    check(report, record["order_payload"]["client_order_id"])
    write_new(folder / f"{kind}.json", report)
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    if sys.argv[1:] not in (["--measure-only"], ["--practice-only"]):
        sys.exit("expected --measure-only or --practice-only")
    os.umask(0o077)
    try:
        run(Path(__file__).resolve().parents[1], sys.argv[1] == "--practice-only")
    except (OSError, ValueError, KeyError, TypeError, subprocess.CalledProcessError) as error:
        sys.exit(f"Timing failed: {error}")
