#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

run() {
  echo
  echo "> $*"
  "$@"
}

if ! command -v cargo >/dev/null 2>&1; then
  echo "quality gate requires a Rust toolchain; run ./scripts/bootstrap-dev-env.sh" >&2
  exit 2
fi
# CI builds every crate with the toolchain rust-toolchain.toml pins; formatting
# and lints differ between versions, so the gate refuses any other.
RUST_CHANNEL="$(sed -n 's/^channel *= *"\([^"]*\)".*/\1/p' rust-toolchain.toml)"
RUSTC_VERSION="$(rustc --version)"
case "$RUSTC_VERSION" in
  "rustc $RUST_CHANNEL "*) ;;
  *)
    echo "quality gate requires Rust $RUST_CHANNEL (rust-toolchain.toml), found: $RUSTC_VERSION" >&2
    echo "install it with: rustup toolchain install $RUST_CHANNEL --profile minimal --component rustfmt --component clippy" >&2
    exit 2
    ;;
esac
# Developer opt-in. Never install tools from the gate or run proofs in CI.
if [ -z "${CI:-}" ]; then
  run ./scripts/verify.sh --if-installed
fi
# Tests read generated data the lock pins (docs/reference/testing.md).
./scripts/fetch-test-data.sh --check

run cargo fmt --all --check
run cargo clippy --workspace --all-targets --features kassiber-journals/test-harness --locked -- -D warnings
run cargo test --workspace --features kassiber-journals/test-harness --locked
run cargo run --locked -p kassiber-mutation-check -- check
run scripts/check-ledger-features.sh
run scripts/check-cli-archive.sh
run python3 -I -m unittest discover -s tests/tooling -t .
run python3 -I -m unittest discover -s tests/integration -t . -p test_product_free.py
# Frozen custody recordings (docs/reference/testing.md#custody-recordings) are
# local; replay them when this machine has them.
if [ -n "${KASSIBER_CUSTODY_REPLAY_DIR:-}" ]; then
  run cargo run --release --locked -p kassiber-custody --example custody-replay -- "$KASSIBER_CUSTODY_REPLAY_DIR"
fi
# Run only the `test-observer`-gated targets; `chokepoint` and `dependencies`
# already ran in the workspace pass above.
run cargo test -p kassiber-net --features test-observer --locked --lib --test startup
run cargo clippy -p kassiber -p kassiber-daemon -p kassiber-runtime --all-targets --features kassiber/test-harness --locked -- -D warnings
run cargo test -p kassiber --features test-harness --locked
# The part of the verifier crate the product builds; it is its own workspace.
run cargo test --manifest-path crates/kassiber-verify/Cargo.toml --locked --no-default-features --features qr,scan,ledger
run cargo test -p kassiber-reports --locked --features proof-reader --lib report_design::replay
run cargo test -p kassiber-wallets --features test-harness --locked --test freshness
run cargo build -p kassiber --features test-harness --locked
run scripts/check-no-test-tape.sh --expect-tape target/debug/kassiber
# The desktop app is its own Cargo workspace (the root one excludes it): format, clippy with
# and without Rune's agent tooling, and its unit tests (the scene check runs on demand).
run crates/kassiber-desktop/packaging/ci/rune-checks.sh --skip-scenes

echo
echo "quality gate passed"
