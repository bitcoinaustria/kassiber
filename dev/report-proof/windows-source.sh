#!/usr/bin/env bash
# RISC Zero 3.2 unconditionally builds the Unix-only r0vm actor. Exclude
# that transport and its re-exports for native Windows. Keep LocalProver,
# execution, receipt verification, and the dependency graph unchanged.
set -euo pipefail
out=${1:?expected a fresh staging directory}
crate=risc0-zkvm-3.2.0
cache=${CARGO_HOME:-$HOME/.cargo}
if command -v cygpath >/dev/null 2>&1; then cache=$(cygpath -u "$cache"); fi
archive=( "$cache"/registry/cache/index.crates.io-*/"$crate.crate" )
[[ -f "${archive[0]}" && ! -e "$out/$crate" ]]
digest=4be6cce26f6f4b2513dcfb3a682a56d2104fc184e161ba56680dce11476facb9
printf '%s  %s\n' "$digest" "${archive[0]}" | sha256sum -c -
tar -xzf "${archive[0]}" -C "$out"
cd "$out/$crate/src"
sed -i '/default::DefaultProver,/d' lib.rs
sed -i -e '/^pub(crate) mod default;$/d' \
       -e 's/default::DefaultProver, //' \
       -e '/"actor" => Rc::new(DefaultProver/d' host/client/prove/mod.rs
