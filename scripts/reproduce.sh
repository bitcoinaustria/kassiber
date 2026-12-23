#!/usr/bin/env bash
# Rebuild Kassiber's Linux release binaries and check them against a release.
#
#   git checkout v0.X.Y
#   # First authenticate both downloads against the signed release manifest.
#   scripts/reproduce.sh --compare ~/Downloads/kassiber-v0.X.Y
#
# Builds the `kassiber` CLI and the `kassiber-ui` desktop binary in the pinned
# container (local Docker or Podman with linux/amd64 support) and prints their
# SHA-256. With --compare DIR, it checks the CLI in kassiber-cli-linux-x64.tar.gz
# and both the desktop executable and its bundled CLI in kassiber-linux-x64.deb.
#
# --channel is the build channel the release was built with: `prerelease`
# (the default) for tagged releases, `release` or `dev` otherwise; the
# published binary's `kassiber --version` shows it.
#
# The packages around the binaries (deb, rpm, AppImage, archive metadata) and
# the macOS and Windows downloads are not reproducible yet; see
# docs/reference/rust-packaging.md#reproducibility.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"

usage() { sed -n '2,19p' "$0" | sed 's/^# \{0,1\}//'; }
channel=prerelease compare=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --channel) channel="${2:-}"; shift 2 ;;
    --compare)
      [ -n "${2:-}" ] || { echo "--compare needs a directory with the release downloads" >&2; exit 2; }
      compare="$2"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
  esac
done
case "$channel" in dev|prerelease|release) ;; *) echo "--channel is dev, prerelease or release" >&2; exit 2 ;; esac
# A host symlink to an external build tree need not resolve in the container.
for dir in target target/reproduce crates/kassiber-desktop/target; do
  if [ -L "$ROOT/$dir" ]; then
    echo "Use a clean checkout without a symlink at $dir" >&2
    exit 2
  fi
done
if [ -n "$compare" ]; then
  [ -d "$compare" ] || { echo "--compare needs a directory with the release downloads: $compare" >&2; exit 2; }
  compare="$(cd "$compare" && pwd -P)"
  case "$compare/" in
    "$ROOT/target/reproduce/"*) echo "--compare must be outside target/reproduce" >&2; exit 2 ;;
  esac
  for file in kassiber-cli-linux-x64.tar.gz kassiber-linux-x64.deb; do
    [ -f "$compare/$file" ] || { echo "missing $compare/$file" >&2; exit 1; }
  done
fi
cd "$ROOT"

commit="$(git rev-parse HEAD)"
# The commit time, as release CI uses, not an epoch the environment carries.
SOURCE_DATE_EPOCH="$(git show -s --format=%ct "$commit")"
export SOURCE_DATE_EPOCH
if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
  echo "warning: the checkout has local changes; the binaries will not match a release" >&2
fi

mkdir -p target/reproduce
# Native dependencies such as openssl-sys can reuse an earlier commit's
# SOURCE_DATE_EPOCH. Give each rebuild fresh targets at the same paths as CI.
work="$(mktemp -d "$ROOT/target/rebuild.XXXXXXXX")"
trap 'rm -rf "$work"' EXIT
mkdir "$work/cli" "$work/desktop"

echo "== Rebuild the portable calculation program from this checkout"
scripts/release-container.sh --rebuild "$work" bash -eu -c '
  export RISC0_RUST=/kassiber/target/risc0-rust
  export CARGO_TARGET_DIR=/kassiber/target/guest
  dev/report-proof/install-toolchain.sh
  dev/report-proof/guest/build.sh
'
guest=target/guest/riscv32im-risc0-zkvm-elf/release/kassiber-ledger-guest

echo "== CLI (commit $commit, channel $channel)"
scripts/release-container.sh --rebuild "$work" env KASSIBER_LEDGER_ELF="$guest" scripts/build-rust-cli.sh \
  --target x86_64-unknown-linux-gnu --channel "$channel" --commit "$commit" \
  --output target/dist

echo "== Desktop"
scripts/release-container.sh --rebuild "$work" env KASSIBER_LEDGER_ELF="$guest" scripts/build-desktop-release.sh
# Keep the pair together even if another run finishes before verification.
out="$(mktemp -d "target/reproduce/$channel.XXXXXXXX")"
mv "$work/cli/dist/kassiber" "$out/kassiber"
mv "$work/desktop/release/kassiber-desktop" "$out/kassiber-ui"

echo
scripts/release-container.sh --verify "$out" "$compare"
