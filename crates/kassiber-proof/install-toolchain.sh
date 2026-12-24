#!/usr/bin/env bash
# Fetches what guests/build.sh needs into the folder given as $1 (Linux
# x86-64) and prints the variables to set. Release builders and people who
# want to rebuild the proof programs need it, nobody else.
set -euo pipefail
folder=${1:?expected an empty folder}
mkdir -p "$folder"
folder=$(cd "$folder" && pwd -P)
revision=5464aee6244a9ce642bffe7a4aa4968a2c9587fb
grep -q "rev = \"$revision\"" "$(dirname "$0")/Cargo.toml"

# The C library and linker parts of the tax program's standard library.
name=zeroos-musl-toolchain-musl-1.2.3-gcc-9.4.0-Linux-x86_64.tar.gz
curl -fsSL --retry 3 -o "$folder/$name" \
  "https://github.com/LayerZero-Labs/ZeroOS/releases/download/musl-toolchain-musl-1.2.3-gcc-9.4.0/$name"
echo "35042f1795a80870bc8bcba8ebd59c8d6ea6241dbb7755ca6b65144b4ae59db7  $folder/$name" |
  sha256sum --check --quiet
tar -xzf "$folder/$name" -C "$folder"

# The build tool, from the revision the proof system itself is pinned to.
rustup component add rust-src >&2
cargo install --quiet --locked --root "$folder" --bin jolt \
  --git https://www.github.com/a16z/jolt --rev "$revision" jolt >&2

cat <<E2
export JOLT="$folder/bin/jolt"
export RISCV_MUSL_PATH="$folder/musl/riscv64-linux-musl/lib"
export RISCV_GCC_PATH="$folder/musl/lib/gcc/riscv64-linux-musl/9.4.0"
export RISCV_OBJCOPY="$folder/musl/bin/riscv64-linux-musl-objcopy"
E2
