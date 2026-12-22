"""Keep wallet observations separate from canonical execution state."""
import tempfile
from pathlib import Path

import pilot_posttrade_paths as paths


def location(root):
    output = paths.directory(root / "artifacts") / "coinbase-pilot-wallet"
    paths.require_ignored(root, output)
    return output


def fresh(parent, prefix):
    return Path(tempfile.mkdtemp(prefix=prefix, dir=paths.directory(parent)))


def new_run(root):
    output = location(root)
    output.mkdir(mode=0o700, exist_ok=True)
    return fresh(output, "run-")


def existing(root, name, observation):
    folder = paths.directory(Path(name))
    run = folder.parent if observation else folder
    if run.parent != location(root) or not run.name.startswith("run-"):
        raise ValueError("expected original wallet run")
    if observation and not folder.name.startswith("observation-"):
        raise ValueError("expected original observation")
    return run, folder
