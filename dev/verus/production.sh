#!/usr/bin/env bash
# Optional differential tests against the compiled workspace crates. Keep
# these outside Cargo's test discovery and the local proof gate.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
work="$(mktemp -d "${TMPDIR:-/tmp}/kassiber-production.XXXXXXXX")"
trap 'rm -rf "$work"' EXIT
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH" RUSTUP_AUTO_INSTALL=0
# Ask Cargo for the exact artifacts. A target directory can contain several
# builds of serde_json with different feature sets.
cargo build --offline --locked -p kassiber-custody -p kassiber-tax-core \
  --message-format=json-render-diagnostics |
  sed -nE 's#.*"filenames":\["([^"]*/lib(serde_json|kassiber_custody|kassiber_tax_core)[^"]*\.rlib)".*#\2=\1#p' > "$work/libs"
args=()
for name in serde_json kassiber_custody kassiber_tax_core; do
  path="$(sed -n "s/^$name=//p" "$work/libs")"
  [[ -f $path ]] || { echo "Expected one Cargo artifact for $name" >&2; exit 1; }
  args+=(--extern "$name=$path" -L "dependency=$(dirname "$path")")
done
# Reuse the public compute request builders and the same book tests.
cat tax-engine/core/tests/book_settings.rs dev/verus/production.rs > "$work/check.rs"
rustc --edition 2021 --test "$work/check.rs" "${args[@]}" -o "$work/check"
"$work/check"
