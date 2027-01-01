#!/usr/bin/env bash

set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"

cd "$ROOT"

export CARGO_NET_OFFLINE=true
export PYTHONDONTWRITEBYTECODE=1

printf '\n=== Rust toolchain ===\n'

if [[ "$(rustc --version)" != "rustc 1.97.0 "* ]]; then
    echo "ERROR: expected Rust 1.97.0" >&2
    exit 1
fi

rustc --version
cargo --version

printf '\n=== Workspace dependencies ===\n'

test -f ../planck/rust/planck-wire/Cargo.toml

printf '\n=== Repository hygiene ===\n'

if [[ -n "$(git ls-files -ci --exclude-standard)" ]]; then
    echo "ERROR: tracked files match ignore rules; inspect locally" >&2
    exit 1
fi

for path in \
    .env_dev \
    secrets/example.key \
    artifacts/probe \
    data/probe \
    state/probe \
    target/probe \
    integrations/riskrt/target/probe
do
    git check-ignore --no-index -q "$path" || {
        echo "ERROR: not ignored: $path" >&2
        exit 1
    }
done

printf '\n=== Formatting ===\n'

cargo fmt --all -- --check

printf '\n=== Workspace compilation ===\n'

cargo check \
    --offline \
    --locked \
    --workspace \
    --all-targets

printf '\n=== Workspace tests ===\n'

cargo test \
    --offline \
    --locked \
    --workspace

printf '\n=== Workspace Clippy ===\n'

cargo clippy \
    --offline \
    --locked \
    --workspace \
    --all-targets \
    -- -D warnings

printf '\n=== Live adapter compilation ===\n'

cargo check \
    --offline \
    --locked \
    -p pauli-submit \
    --all-targets \
    --features live-trading

printf '\n=== Live adapter synthetic regression tests ===\n'

cargo test \
    --offline \
    --locked \
    -p pauli-submit \
    --features live-trading

cargo clippy \
    --offline \
    --locked \
    -p pauli-submit \
    --all-targets \
    --features live-trading \
    -- -D warnings

printf '\n=== Configurable passive policy regression ===\n'

bash scripts/passive_policy_demo.sh

printf '\n=== Configurable passive preview diagnostic regression ===\n'

cargo test --offline --locked -p pauli-intent --example passive_preview

printf '\n=== Configurable marketable IOC policy regression ===\n'

bash scripts/ioc_policy_demo.sh

printf '\n=== Configurable offline spot sell policies ===\n'

bash scripts/sell_policy_demo.sh

printf '\n=== Configurable IOC preview diagnostic regression ===\n'

cargo test --offline --locked -p pauli-intent --example ioc_preview_diagnostic
bash scripts/ioc_preview_diagnostic_demo.sh

printf '\n=== IOC preview regression ===\n'

cargo test \
    --offline \
    --locked \
    -p pauli-intent \
    --example ioc_preview

cargo run \
    --offline \
    --locked \
    -p pauli-intent \
    --example ioc_preview \
    -- --offline

printf '\n=== Standalone riskrt integration ===\n'

integration=integrations/riskrt/Cargo.toml

cargo fmt \
    --manifest-path "$integration" \
    --all \
    -- --check

cargo test \
    --offline \
    --locked \
    --manifest-path "$integration"

cargo clippy \
    --offline \
    --locked \
    --manifest-path "$integration" \
    --all-targets \
    -- -D warnings

printf '\n=== Spot sell preview diagnostic regression ===\n'

cargo test --offline --locked -p pauli-intent --example sell_preview_diagnostic
bash scripts/sell_preview_diagnostic_demo.sh

printf '\n=== Durable spot sell risk binding (fixture only) ===\n'

bash scripts/sell_risk_binding_demo.sh

printf '\n=== Durable spot sell execution and recovery simulation ===\n'

bash scripts/sell_simulation_demo.sh

printf '\n=== Preview-bound fixture spot sell admission ===\n'

bash scripts/sell_preview_admission_demo.sh

printf '\n=== Durable IOC risk binding (fixture only) ===\n'

bash scripts/ioc_risk_binding_demo.sh

printf '\n=== Durable IOC execution and recovery simulation ===\n'

bash scripts/ioc_simulation_demo.sh

printf '\n=== Preview-bound fixture IOC admission ===\n'

bash scripts/ioc_preview_admission_demo.sh

printf '\n=== Preview-bound risk authorization (fixture only) ===\n'

bash scripts/preview_authorization_demo.sh

printf '\n=== Offline spot product contract ===\n'

bash scripts/spot_contract_demo.sh

printf '\n=== Offline product-scoped spot policies ===\n'

bash scripts/spot_policy_demo.sh
cargo run --quiet --locked --offline -p pauli-intent --example market_buy -- --offline

printf '\n=== Durable ETH risk binding (fixture only) ===\n'

bash scripts/eth_risk_binding_demo.sh

printf '\n=== ETH preview diagnostics (fixture only) ===\n'

cargo test --offline --locked -p pauli-intent --example eth_preview_diagnostic
bash scripts/eth_preview_diagnostic_demo.sh

printf '\n=== Durable ETH execution and recovery simulation ===\n'

bash scripts/eth_simulation_demo.sh

printf '\n=== ETH preview-bound fixture admission ===\n'

bash scripts/eth_preview_admission_demo.sh

printf '\n=== Python regression tests ===\n'

python3 -m unittest discover \
    -s scripts/tests \
    -v

printf '\n=== Release build ===\n'

cargo build \
    --offline \
    --locked \
    --workspace \
    --release

git diff --check

printf '\nPAULI OFFLINE VALIDATION PASSED\n'
printf 'No authenticated venue example was invoked.\n'
