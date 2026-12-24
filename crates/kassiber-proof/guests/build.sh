#!/usr/bin/env bash
# Builds the three proof programs into the directory given as $1.
# Needs JOLT (the pinned `jolt` tool) and, for the tax program's standard
# library, RISCV_MUSL_PATH and RISCV_GCC_PATH; see ../install-toolchain.sh.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${JOLT:?set JOLT to the pinned jolt tool}"
: "${RISCV_OBJCOPY:?set RISCV_OBJCOPY to the objcopy of the pinned toolchain}"
out=${1:?expected output directory}
mkdir -p "$out"
out=$(cd "$out" && pwd)
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS
build() { # NAME MODE STACK HEAP
  JOLT_FUNC_NAME=$1 CARGO_BUILD_BUILD_DIR="$out/build-$1" \
    "$JOLT" build -p "kassiber-proof-$1" --mode "$2" --stack-size "$3" --heap-size "$4" \
    -- --locked --release --target-dir "$out/target-$1" --features guest
  # The loader needs the mapping symbols, which tell code from data. The rest
  # only makes every proof larger: the program travels with it.
  "$RISCV_OBJCOPY" --wildcard --strip-all --keep-symbol='$x*' --keep-symbol='$d*' \
    --remove-section=.comment \
    "$out/target-$1"/riscv64imac-*/release/"kassiber-proof-$1" "$out/$1.elf"
}
# These sizes must match the attributes in each guest and src/program.rs.
build report std 1048576 33554432
build funds no-std 65536 1048576
build owned no-std 65536 1048576
