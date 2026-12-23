#!/usr/bin/env bash
# The pinned RISC Zero toolchain ships its own target std. The engine's
# workspace MSRV is for host builds, ahead of the zkVM fork.
set -euo pipefail
cd "$(dirname "$0")"
: "${RISC0_RUST:?set RISC0_RUST to the extracted risc0/rust r0.1.97.0}"
# Host package optimizations must not override the guest's pinned profile.
unset CARGO_PROFILE_RELEASE_OPT_LEVEL CARGO_PROFILE_RELEASE_CODEGEN_UNITS \
    CARGO_PROFILE_RELEASE_LTO CARGO_PROFILE_RELEASE_DEBUG CARGO_PROFILE_RELEASE_STRIP \
    CARGO_ENCODED_RUSTFLAGS RUSTFLAGS
export RUSTC="$RISC0_RUST/bin/rustc" RUSTDOC="$RISC0_RUST/bin/rustdoc"
export CARGO_TARGET_RISCV32IM_RISC0_ZKVM_ELF_RUSTFLAGS="-C passes=lower-atomic -C link-arg=-Ttext=0x00200800 -C link-arg=--fatal-warnings -C panic=abort --cfg getrandom_backend=\"custom\" --remap-path-prefix=$(cd ../../.. && pwd)=kassiber --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=cargo --remap-path-prefix=$RISC0_RUST=rust"
cargo build --locked --release --ignore-rust-version --target riscv32im-risc0-zkvm-elf "$@"
