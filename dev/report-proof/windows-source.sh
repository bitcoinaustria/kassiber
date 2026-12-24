#!/usr/bin/env bash
# Stage Windows-only fixes in private copies of the locked crates.
set -euo pipefail
out=${1:?expected a fresh staging directory}
cache=${CARGO_HOME:-$HOME/.cargo}
if command -v cygpath >/dev/null 2>&1; then cache=$(cygpath -u "$cache"); fi

stage_crate() {
  local crate=$1 digest=$2
  local archive=( "$cache"/registry/cache/index.crates.io-*/"$crate.crate" )
  [[ -f "${archive[0]}" && ! -e "$out/$crate" ]]
  printf '%s  %s\n' "$digest" "${archive[0]}" | sha256sum -c -
  tar -xzf "${archive[0]}" -C "$out"
}

# Escape the canonical path as a Rust string literal in the generated table.
# With display(), include_bytes! interprets Windows separators as escapes.
stage_crate risc0-circuit-keccak-4.2.0 a440e2f46c4aaa8cc88257854548e575651a698aa0a6483d608973478ab90d3e
sed -i -e '/include_bytes!/s/\\"{}\\"/{:?}/' \
       -e 's/^            zkr_path.display()$/            zkr_path/' \
       "$out/risc0-circuit-keccak-4.2.0/build.rs"

# Exclude only the Unix-only r0vm actor and its re-exports. Keep LocalProver.
stage_crate risc0-zkvm-3.2.0 4be6cce26f6f4b2513dcfb3a682a56d2104fc184e161ba56680dce11476facb9
cd "$out/risc0-zkvm-3.2.0/src"
sed -i '/default::DefaultProver,/d' lib.rs
sed -i -e '/^pub(crate) mod default;$/d' \
       -e 's/default::DefaultProver, //' \
       -e '/"actor" => Rc::new(DefaultProver/d' host/client/prove/mod.rs
