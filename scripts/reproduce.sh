#!/usr/bin/env bash
# Rebuild Kassiber's Linux release binaries and check them against a release.
#
#   git checkout v0.X.Y
#   scripts/reproduce.sh --compare ~/Downloads/kassiber-v0.X.Y
#
# Builds the `kassiber` CLI and the `kassiber-ui` desktop binary in the pinned
# container (scripts/release-container.sh; needs Docker or Podman) and prints
# their SHA-256. With --compare DIR, it takes the same two binaries out of the
# release downloads in DIR (kassiber-cli-linux-x64.tar.gz and
# kassiber-linux-x64.deb) and reports whether they are byte-identical.
#
# --channel is the build channel the release was built with: `prerelease`
# (the default) for tagged releases, `release` or `dev` otherwise; the
# published binary's `kassiber --version` shows it.
#
# The packages around the binaries (deb, rpm, AppImage, archive metadata) and
# the macOS and Windows downloads are not reproducible yet; see
# docs/reference/rust-packaging.md#reproducibility.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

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
if [ -n "$compare" ]; then
  [ -d "$compare" ] || { echo "--compare needs a directory with the release downloads: $compare" >&2; exit 2; }
  compare="$(cd "$compare" && pwd -P)"
  case "$compare/" in
    "$(pwd -P)/target/reproduce/"*) echo "--compare must be outside target/reproduce, which this script clears" >&2; exit 2 ;;
  esac
fi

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
echo "Rebuilt (in $out):"
(cd "$out" && sha256sum kassiber kassiber-ui)
[ -n "$compare" ] || exit 0

published="$out/published"
mkdir -p "$published"
archive="$compare/kassiber-cli-linux-x64.tar.gz"
deb="$compare/kassiber-linux-x64.deb"
[ -f "$archive" ] || { echo "missing $archive" >&2; exit 1; }
[ -f "$deb" ] || { echo "missing $deb" >&2; exit 1; }

tar -xzf "$archive" -C "$published" kassiber-cli-linux-x64/kassiber
mv "$published/kassiber-cli-linux-x64/kassiber" "$published/kassiber"
deb_tree="$published/deb"
mkdir -p "$deb_tree"
if command -v dpkg-deb >/dev/null 2>&1; then
  dpkg-deb -x "$deb" "$deb_tree"
else
  (cd "$deb_tree" && ar x "$deb" && tar -xf data.tar.* ./usr/bin/kassiber-ui)
fi
mv "$deb_tree/usr/bin/kassiber-ui" "$published/kassiber-ui"

# Only regular files count: a symlink in a download would compare whatever it
# points at, such as the rebuilt binary itself.
for binary in kassiber kassiber-ui; do
  if [ -L "$published/$binary" ] || [ ! -f "$published/$binary" ]; then
    echo "$binary in the downloads is not a regular file" >&2
    exit 1
  fi
done

echo
echo "Published (from $compare):"
(cd "$published" && sha256sum kassiber kassiber-ui)
status=0
for binary in kassiber kassiber-ui; do
  if cmp -s "$out/$binary" "$published/$binary"; then
    echo "$binary: identical"
  else
    echo "$binary: DIFFERS"
    status=1
  fi
done
exit "$status"
