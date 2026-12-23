#!/usr/bin/env bash
# Build the shipped Rune desktop binary: crates/kassiber-desktop in release mode
# without agent tooling, at the crate's usual output path
# (${CARGO_TARGET_DIR:-crates/kassiber-desktop/target}/release/kassiber-desktop).
#
# Release CI and the local packaging scripts share this script, so the published
# app and a locally rebuilt one come from the same command. Like
# scripts/build-rust-cli.sh, it keeps the build machine out of the bytes: the
# checkout and Cargo home paths are remapped, SOURCE_DATE_EPOCH defaults to the
# commit time, and the binary carries no debug info and, except on macOS (where
# packaging/macos/build-app.sh strips with Xcode's strip), no symbols. See
# docs/reference/rust-packaging.md#reproducibility.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

case "${1:-}" in
  "") ;;
  -h|--help) sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
  *) echo "Usage: scripts/build-desktop-release.sh" >&2; exit 2 ;;
esac

native_path() {
  # rustc on Windows sees drive-letter paths, not Git Bash's /d/... form.
  if command -v cygpath >/dev/null 2>&1; then cygpath -w "$1"; else printf '%s' "$1"; fi
}
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
# Cargo splits RUSTFLAGS on spaces, which breaks a checkout path that has one.
# CARGO_ENCODED_RUSTFLAGS takes one flag per \x1f-separated field and, when
# set (even empty), wins over RUSTFLAGS, so the caller's RUSTFLAGS move over
# into it, tokenized as Cargo does: split at spaces, each piece trimmed of
# surrounding whitespace, empty pieces dropped.
sep=$'\x1f'
rustflags="${CARGO_ENCODED_RUSTFLAGS-}"
if [ -z "${CARGO_ENCODED_RUSTFLAGS+set}" ] && [ -n "${RUSTFLAGS:-}" ]; then
  IFS=' ' read -r -d '' -a caller_flags <<<"$RUSTFLAGS" || true
  for flag in ${caller_flags[@]+"${caller_flags[@]}"}; do
    flag="${flag#"${flag%%[![:space:]]*}"}"
    flag="${flag%"${flag##*[![:space:]]}"}"
    [ -z "$flag" ] || rustflags="${rustflags:+$rustflags$sep}$flag"
  done
fi
for flag in "--remap-path-prefix=$(native_path "$ROOT")=/kassiber" \
  "--remap-path-prefix=$(native_path "$cargo_home")=/cargo"; do
  rustflags="${rustflags:+$rustflags$sep}$flag"
done

# The crate's release profile keeps line tables for local runs; the shipped
# binary carries no debug info at all.
build_env=(CARGO_PROFILE_RELEASE_DEBUG=false)
# A source tree without Git metadata builds without the commit-time default.
if [ -z "${SOURCE_DATE_EPOCH:-}" ]; then
  SOURCE_DATE_EPOCH="$(git show -s --format=%ct HEAD 2>/dev/null || true)"
fi
if [ -n "$SOURCE_DATE_EPOCH" ]; then build_env+=(SOURCE_DATE_EPOCH="$SOURCE_DATE_EPOCH"); fi
case "$(uname -s)" in
  # rust-objcopy from a minimal toolchain cannot strip Mach-O (see
  # build-rust-cli.sh); build-app.sh runs `strip -x` on the binary.
  Darwin) build_env+=(CARGO_PROFILE_RELEASE_STRIP=false) ;;
  *) build_env+=(CARGO_PROFILE_RELEASE_STRIP=symbols) ;;
esac

source dev/report-proof/release-flags.sh
build_env+=(CARGO_ENCODED_RUSTFLAGS="$rustflags")
windows_target=""
if [ "${#proof_args[@]}" -ne 0 ] && command -v cygpath >/dev/null 2>&1; then
  windows_target=x86_64-pc-windows-msvc
  proof_args+=(--target "$windows_target")
fi
cd crates/kassiber-desktop
env "${build_env[@]}" cargo build --release --locked --no-default-features \
  ${proof_args[@]+"${proof_args[@]}"}
if [ -n "$windows_target" ]; then
  # Keep the existing installer input path after an explicit target build.
  out=$(cygpath -u "${CARGO_TARGET_DIR:-$PWD/target}")
  mkdir -p "$out/release"
  cp "$out/$windows_target/release/kassiber-desktop.exe" "$out/release/"
fi
