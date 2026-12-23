#!/usr/bin/env bash
# Linux x86-64 build input for the portable guest. Only release builders need it.
set -euo pipefail
: "${RISC0_RUST:?set the destination for the RISC Zero Rust toolchain}"
mkdir -p "$RISC0_RUST"
archive=$(mktemp)
trap 'rm -f "$archive"' EXIT
curl -fsSL --retry 3 https://github.com/risc0/rust/releases/download/r0.1.97.0/rust-toolchain-x86_64-unknown-linux-gnu.tar.gz -o "$archive"
echo "100b597d605b706bec94e1d32bfaaf5851df8d75173f986d4b56a3e90916be53  $archive" | sha256sum --check
tar -xzf "$archive" -C "$RISC0_RUST"
