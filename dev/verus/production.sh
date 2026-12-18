#!/usr/bin/env bash
# Optional differential tests against the compiled workspace crates. Keep
# these outside Cargo's test discovery and the local proof gate.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
export EXTENDED=0
if [[ ${1-} == --extended ]]; then
  export EXTENDED=1
  shift
fi
if (( $# > 2 )) || [[ ! ${1-100} =~ ^[1-9][0-9]*$ || ! ${2-0} =~ ^[0-9]+$ ]]; then
  echo "Usage: dev/verus/production.sh [--extended] [number-of-seeds [first-seed]]" >&2
  exit 2
fi
export SEEDS=${1-100} FIRST_SEED=${2-0}
echo "Checking $SEEDS seeds from $FIRST_SEED with fifteen books per seed"
work="$(mktemp -d "${TMPDIR:-/tmp}/kassiber-production.XXXXXXXX")"
trap 'rm -rf "$work"' EXIT
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH" RUSTUP_AUTO_INSTALL=0
# Ask Cargo for the exact artifacts. A target directory can contain several
# builds of serde_json with different feature sets.
cargo build --offline --locked --release -p kassiber-pyjson -p kassiber-custody -p kassiber-tax-core \
  --message-format=json-render-diagnostics |
  sed -nE 's#.*"filenames":\["([^"]*/lib(serde_json|kassiber_pyjson|kassiber_custody|kassiber_tax_core)(-[[:xdigit:]]+)?\.rlib)".*#\2=\1#p' > "$work/libs"
args=()
for name in serde_json kassiber_pyjson kassiber_custody kassiber_tax_core; do
  path="$(sed -n "s/^$name=//p" "$work/libs")"
  [[ -f $path ]] || { echo "Expected one Cargo artifact for $name" >&2; exit 1; }
  args+=(--extern "$name=$path" -L "dependency=$(dirname "$path")")
done
# Reuse the public compute request builders and the same book tests.
cat tax-engine/core/tests/book_settings.rs dev/verus/production.rs > "$work/check.rs"
cp dev/verus/histories.rs "$work/"
rustc --edition 2021 --test "$work/check.rs" "${args[@]}" -o "$work/check"
"$work/check"
