#!/usr/bin/env bash
# Local Verus checks. Only an explicit --install can download a tool.
set -euo pipefail

usage() {
  echo "Usage: scripts/verify.sh [tax|custody|reports|--install [release.zip]|--if-installed]"
}

suite=all
case "${1:-}" in
  tax|custody|reports) suite=$1 ;;
  --install|--if-installed|"") ;;
  --help|-h) usage; exit 0 ;;
  *) usage >&2; exit 2 ;;
esac
if (( $# > 2 )) || { (( $# == 2 )) && [[ $1 != --install ]]; }; then
  usage >&2
  exit 2
fi

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
base="${XDG_DATA_HOME:-$HOME/.local/share}/kassiber-verus"
version=0.2026.11.02.8bf68ee
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) platform=x86-linux ;;
  Linux-aarch64) platform=arm64-linux ;;
  Darwin-x86_64) platform=x86-macos ;;
  Darwin-arm64) platform=arm64-macos ;;
  *)
    if [[ ${1:-} == --if-installed ]]; then
      echo "Local proofs skipped. Verus is unavailable for this platform."
      exit 0
    fi
    echo "Local Verus checks support Linux and macOS on x86_64 or arm64." >&2
    exit 2 ;;
esac

if [[ ${1:-} == --if-installed ]]; then
  # Opt in per platform, across worktrees. A stale pin for this platform
  # still requires an explicit upgrade.
  installed=false
  for directory in "$base"/*/"verus-$platform"; do
    if [[ -d $directory ]]; then installed=true; break; fi
  done
  if [[ $installed == false ]]; then
    echo "Local proofs skipped. Enable them with ./scripts/verify.sh --install"
    exit 0
  fi
fi

asset="verus-$version-$platform.zip"
digest="$(awk -v file="$asset" '$2 == file { print $1 }' "$root/dev/verus/releases.sha256")"
[[ $digest =~ ^[0-9a-f]{64}$ ]] || { echo "Missing digest for $asset" >&2; exit 1; }
pin="$version-$digest"
dest="$base/$pin/verus-$platform"
verus="$dest/verus"
tmp="$(mktemp -d "${TMPDIR:-/tmp}/kassiber-verus.XXXXXXXX")"
stage=
cleanup() {
  rm -rf "$tmp"
  if [[ -n $stage ]]; then rm -rf "$stage"; fi
}
trap cleanup EXIT

if [[ ${1:-} == --install && ! -x $verus ]]; then
  if [[ $# == 2 ]]; then
    cp "$2" "$tmp/$asset"
  else
    curl -fsSL --proto '=https' --retry 4 --retry-connrefused --connect-timeout 15 -o "$tmp/$asset" \
      "https://github.com/verus-lang/verus/releases/download/release/$version/$asset"
  fi
  if command -v sha256sum >/dev/null; then
    actual="$(sha256sum "$tmp/$asset")"
  else
    actual="$(shasum -a 256 "$tmp/$asset")"
  fi
  [[ ${actual%% *} == "$digest" ]] || { echo "SHA-256 mismatch for $asset" >&2; exit 1; }
  # TMPDIR may be on another filesystem. Publish the entire pin in one
  # rename and never overwrite a concurrent install from another worktree.
  mkdir -p "$base"
  stage="$(mktemp -d "$base/.install.XXXXXXXX")"
  unzip -q "$tmp/$asset" -d "$stage/$pin"
  [[ -x "$stage/$pin/verus-$platform/verus" ]] || {
    echo "Unexpected Verus archive layout for $asset" >&2
    exit 1
  }
  mv -n "$stage/$pin" "$base/" || [[ -x $verus ]]
  [[ -x $verus ]] || { echo "Cannot publish Verus at $dest" >&2; exit 1; }
  echo "Installed Verus $version in $dest"
fi
if [[ ! -x $verus ]]; then
  echo "Verus $version is missing. Run ./scripts/verify.sh --install" >&2
  exit 2
fi

cd "$root"
# Use rustup directly even when a mise shim precedes it on PATH.
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
RUSTUP_TOOLCHAIN="$(sed -n 's/^channel *= *"\([^"]*\)".*/\1/p' rust-toolchain.toml)"
export RUSTUP_TOOLCHAIN RUSTUP_AUTO_INSTALL=0
if ! rustup which --toolchain "$RUSTUP_TOOLCHAIN" rustc >/dev/null; then
  echo "Install the pinned Rust compiler with ./scripts/bootstrap-dev-env.sh" >&2
  exit 2
fi
info="$("$verus" --version)"
if ! grep -Fxq "  Version: $version" <<< "$info" || ! grep -Fq "Toolchain: $RUSTUP_TOOLCHAIN-" <<< "$info"; then
  echo "Expected Verus $version for Rust $RUSTUP_TOOLCHAIN. Found:" >&2
  echo "$info" >&2
  exit 2
fi
echo "Checking Verus proofs ($suite) with $version"
rustup run "$RUSTUP_TOOLCHAIN" rustc --edition 2021 dev/verus/assemble.rs -o "$tmp/assemble"
"$tmp/assemble" "$suite" > "$tmp/proofs.rs"
"$verus" "$tmp/proofs.rs" --crate-type=lib
