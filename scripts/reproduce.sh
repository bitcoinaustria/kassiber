#!/usr/bin/env bash
# Rebuild Kassiber's Linux release binaries and check them against a release.
#
#   git checkout v0.X.Y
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

usage() { sed -n '2,18p' "$0" | sed 's/^# \{0,1\}//'; }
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
if [ -n "$compare" ]; then
  [ -d "$compare" ] || { echo "--compare needs a directory with the release downloads: $compare" >&2; exit 2; }
  compare="$(cd "$compare" && pwd -P)"
  case "$compare/" in
    "$ROOT/target/reproduce/"*) echo "--compare must be outside target/reproduce, which this script clears" >&2; exit 2 ;;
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

out="$ROOT/target/reproduce"
rm -rf "$out"
mkdir -p "$out"

echo "== CLI (commit $commit, channel $channel)"
scripts/release-container.sh scripts/build-rust-cli.sh \
  --target x86_64-unknown-linux-gnu --channel "$channel" --commit "$commit" \
  --output target/reproduce/cli
cp target/reproduce/cli/kassiber "$out/kassiber"

echo "== Desktop"
scripts/release-container.sh scripts/build-desktop-release.sh
cp crates/kassiber-desktop/target/release/kassiber-desktop "$out/kassiber-ui"

echo
scripts/release-container.sh --verify "$compare"
