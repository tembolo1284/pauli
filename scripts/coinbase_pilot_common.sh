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

    mode="$(stat -c '%a' -- "$file")"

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
