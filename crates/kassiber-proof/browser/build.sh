#!/usr/bin/env bash
# Builds the checker for the page kassiber.app/verify into the folder $1.
# It is the program `kassiber-proof` without the prover, as WebAssembly.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${1:?expected output directory}
mkdir -p "$out"
out=$(cd "$out" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
rev=$(sed -n 's|^akita-params = .*rev = "\([0-9a-f]*\)".*|\1|p' "$here/../Cargo.toml")

# The proof system counts with 32 bits in a browser. Two of its lengths are
# larger than that, so this build widens them.
git init --quiet "$work/akita"
git -C "$work/akita" fetch --quiet --depth 1 https://github.com/LayerZero-Labs/akita.git "$rev"
git -C "$work/akita" checkout --quiet FETCH_HEAD
git -C "$work/akita" apply "$here/akita-32-bit.patch"
{
  echo '[patch."https://github.com/LayerZero-Labs/akita.git"]'
  for crate in "$work"/akita/crates/*/; do
    crate=$(basename "$crate")
    grep -q "^name = \"$crate\"$" "$here/../Cargo.lock" &&
      echo "$crate = { path = \"$work/akita/crates/$crate\" }"
  done
} > "$work/patch.toml"

# A copy without the guests, because the patch changes the lock file. The
# list of tax countries takes its version and license from the root manifest.
mkdir "$work/crates"
tar -cf - --exclude=target --exclude=guests -C "$here/../.." \
  kassiber-proof kassiber-verify tax-countries | tar -xf - -C "$work/crates"
cp "$here/../../../rust-toolchain.toml" "$work/"
{
  echo '[workspace]'
  echo 'members = ["crates/tax-countries"]'
  echo 'exclude = ["akita", "crates/kassiber-proof", "crates/kassiber-verify"]'
  sed -n '/^\[workspace.package\]/,/^$/p' "$here/../../../Cargo.toml"
} > "$work/Cargo.toml"
sed -i.bak 's/^members = .*/members = []/' "$work/crates/kassiber-proof/Cargo.toml"

unset CARGO_ENCODED_RUSTFLAGS
cd "$work/crates/kassiber-proof"
# The page is public, so no folder of this computer may end up in it.
export RUSTFLAGS="--remap-path-prefix=$work=/build --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo --remap-path-prefix=$(rustc --print sysroot)=/rust"
# A length that still does not fit stops the check instead of wrapping.
cargo --config "$work/patch.toml" --config profile.release.overflow-checks=true \
  build --release --no-default-features --features browser \
  --target wasm32-wasip1 --target-dir "${CARGO_TARGET_DIR:-$work/target}"
cp "${CARGO_TARGET_DIR:-$work/target}/wasm32-wasip1/release/kassiber-proof.wasm" "$out/"
if grep -aqF "$HOME/" "$out/kassiber-proof.wasm"; then
  echo "kassiber-proof.wasm names a folder of this computer" >&2
  exit 1
fi
cp "$here/kassiber-proof.js" "$out/"
