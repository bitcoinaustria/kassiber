#!/usr/bin/env bash
# Builds the three proof programs into the directory given as $1. Needs the
# variables ../install-toolchain.sh printed. It works on a copy of the tracked
# files in the same fixed folder, because their path is part of the result.
set -euo pipefail
folder=/tmp/kassiber-proof
: "${JOLT:?source what ../install-toolchain.sh printed}"
[ "$JOLT" = "$folder/bin/jolt" ] || { echo "JOLT must be $folder/bin/jolt" >&2; exit 1; }
out=${1:?expected output directory}
mkdir -p "$out"
out=$(cd "$out" && pwd)
root=$(cd "$(dirname "$0")/../../.." && pwd)
src=$folder/src
rm -rf "$folder/src" "$folder/build"
mkdir -p "$src" "$folder/build"
(cd "$root" && git ls-files -z Cargo.toml Cargo.lock rust-toolchain.toml crates tax-engine |
  tar --null -T - -cf -) | tar -xf - -C "$src"
cd "$src/crates/kassiber-proof"
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_TARGET_DIR
build() { # NAME MODE STACK HEAP
  JOLT_FUNC_NAME=$1 CARGO_BUILD_BUILD_DIR="$folder/build/$1" \
    "$JOLT" build -p "kassiber-proof-$1" --mode "$2" --stack-size "$3" --heap-size "$4" \
    -- --locked --release --target-dir "$folder/build/target-$1" --features guest
  # The loader needs the mapping symbols, which tell code from data. The rest
  # only makes every proof larger: the program travels with it.
  "$RISCV_OBJCOPY" --wildcard --strip-all --keep-symbol='$x*' --keep-symbol='$d*' \
    --remove-section=.comment \
    "$folder/build/target-$1"/riscv64imac-*/release/"kassiber-proof-$1" "$out/$1.elf"
}
# These sizes must match the attributes in each guest and src/program.rs.
build report std 1048576 33554432
build funds no-std 65536 1048576
build owned no-std 65536 1048576
