#!/usr/bin/env bash

# Shared functions for the supervised Coinbase pilot.

pilot_die() {
    printf 'Pilot refused: %s\n' "$1" >&2
    exit 1
}

pilot_require_credentials() {
    local file=.env_dev
    local mode

    [[ -f "$file" && ! -L "$file" ]] ||
        pilot_die "expected a regular local .env_dev file"

    if git ls-files \
        --error-unmatch \
        -- "$file" >/dev/null 2>&1
    then
        pilot_die ".env_dev is tracked by Git"
    fi

    git check-ignore -q -- "$file" ||
        pilot_die ".env_dev is not confirmed ignored by Git"

    # Use the same permission bits on BSD and GNU systems, including set-ID bits.
    mode="$(python3 -I -c '
import os, stat, sys
entry = os.lstat(sys.argv[1])
if not stat.S_ISREG(entry.st_mode) or entry.st_uid != os.geteuid():
    sys.exit(1)
print(format(stat.S_IMODE(entry.st_mode), "o"))
' "$file")" || pilot_die "credential metadata check failed"

    case "$mode" in
        600|400)
            ;;
        *)
            pilot_die "restrict .env_dev with chmod 600 .env_dev"
            ;;
    esac
}

pilot_require_product() {
    case "$1" in
        BTC-USD|ETH-USD)
            ;;
        *)
            pilot_die "unsupported pilot product"
            ;;
    esac
}

pilot_require_budget() {
    local budget="$1"
    local whole fraction cents

    [[ "$budget" =~ ^([0-9]{1,2})(\.([0-9]{1,2}))?$ ]] ||
        pilot_die "budget requires unsigned USD with at most two decimals"

    whole="${BASH_REMATCH[1]}"
    fraction="${BASH_REMATCH[3]:-}00"

    cents=$(( 10#$whole * 100 + 10#${fraction:0:2} ))

    (( cents >= 1 && cents <= 2500 )) ||
        pilot_die "budget must be positive and at most 25.00 USD"
}

pilot_require_artifact_root() {
    local directory="$1"

    [[ ! -L artifacts && ! -L "$directory" ]] ||
        pilot_die "artifact directories must not be symbolic links"

    git check-ignore -q -- "$directory/" ||
        pilot_die "pilot artifact directory is not ignored by Git"

    [[ -z "$(git ls-files -- "$directory")" ]] ||
        pilot_die "pilot artifact directory contains tracked files"
}

# Require the original physical directory. Do not erase a parent symlink
# or a ".." component before handing the path to the Rust checks.
pilot_state_directory() {
    python3 -I - "$1" <<'PY'
from pathlib import Path
import sys

raw = sys.argv[1]
path = Path(raw)
if not raw or ".." in path.parts or any(ord(ch) < 32 for ch in raw):
    sys.exit("invalid state directory")
try:
    physical = path.resolve(strict=True)
except (OSError, RuntimeError):
    sys.exit("state directory unavailable")
if not physical.is_dir() or physical != path.absolute():
    sys.exit("state directory must be physical and existing")
print(physical)
PY
}
