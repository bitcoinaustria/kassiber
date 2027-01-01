#!/usr/bin/env bash
# The worker is deliberately outside cargo --workspace.
set -euo pipefail
cd "$(dirname "$0")/.."
manifest=crates/oi-worker/Cargo.toml
args=(--manifest-path "$manifest" --target-dir "${CARGO_TARGET_DIR:-target}/oi" --locked)
cargo fmt --manifest-path "$manifest" --check
cargo clippy "${args[@]}" --all-targets -- -D warnings
cargo test "${args[@]}"
