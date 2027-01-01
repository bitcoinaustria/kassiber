#!/usr/bin/env bash
# Offline developer check against the same immutable sources used by packaging.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
programs=$(cd "${1:?pass the folder with the pinned report and funds ELF files}" && pwd)
bash "$here/../guests/check.sh" "$programs"
export KASSIBER_PROOF_PROGRAMS="$programs"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
bash "$here/prepare.sh" "$work/host"
image="$work/host/program/src/image"
sed '/^#\[cfg(test)\]/,$d' "$work/host/upstream-elf.rs" > "$image/upstream.rs"
cp "$here/parity.rs" "$image/parity.rs"
printf '\n#[cfg(test)]\nmod upstream;\n' >> "$image/mod.rs"
# Reuse the pinned decoder's ELF fixture builder for ambiguous sections.
awk '/^mod tests [{]$/ { print; print "    include!(\"parity.rs\");"; count++; next }
     {print} END {exit count != 1}' "$image/elf.rs" > "$image/check.rs"
mv "$image/check.rs" "$image/elf.rs"

# Upstream unit tests have extra dev dependencies. Resolve them offline in
# the disposable workspace, seeded with the same pins as the proof helper.
cp "$here/../Cargo.lock" "$work/host/"
sed -n '/^\[patch.crates-io\]/,$p' "$here/../Cargo.toml" >> "$work/host/Cargo.toml"
cargo test --offline --manifest-path "$work/host/Cargo.toml" --lib -p jolt-program --features image
cargo test --offline --manifest-path "$work/host/Cargo.toml" --lib -p jolt-kernels \
    --features akita,zk -- bytecode_read_raf
cargo test --offline --manifest-path "$work/host/Cargo.toml" --lib -p jolt-kernels \
    --no-default-features --features akita,zk -- bytecode_read_raf
