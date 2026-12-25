#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C

usage() {
  echo "Usage: $0 --deb PATH --version VERSION --output PATH [--architecture ARCH] [--release RELEASE]" >&2
}

die() {
  echo "$*" >&2
  exit 2
}

deb=""
version=""
output=""
architecture=""
release="1"
while [ "$#" -gt 0 ]; do
  case "$1" in
    --deb) deb="${2:-}"; shift 2 ;;
    --version) version="${2:-}"; shift 2 ;;
    --output) output="${2:-}"; shift 2 ;;
    --architecture) architecture="${2:-}"; shift 2 ;;
    --release) release="${2:-}"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) die "Unknown argument: $1" ;;
  esac
done

[ -n "$deb" ] || die "--deb is required"
[ -f "$deb" ] || die "Desktop Debian package does not exist: $deb"
[ -n "$version" ] || die "--version is required"
[ -n "$output" ] || die "--output is required"
[ ! -e "$output" ] || die "Output path already exists: $output"
case "$version" in
  *[!0-9A-Za-z.+_~^-]*|""|-*|*-) die "Invalid RPM version: $version" ;;
esac
case "$release" in
  *[!0-9A-Za-z.+_~^]*|""|*-*) die "Invalid RPM release: $release" ;;
esac
# RPM uses `~` for a version that sorts before the corresponding stable
# version. Map SemVer's prerelease separator accordingly (1.2.3-rc.1 becomes
# 1.2.3~rc.1), as the Debian package already does.
rpm_version="${version//-/\~}"
for command in basename cmp dirname dpkg-deb install ln mktemp rpmbuild tar; do
  command -v "$command" >/dev/null 2>&1 || die "$command is required"
done

package_name="$(dpkg-deb -f "$deb" Package)"
deb_version="$(dpkg-deb -f "$deb" Version)"
deb_architecture="$(dpkg-deb -f "$deb" Architecture)"
[ "$package_name" = "kassiber" ] || die "Expected package kassiber, got: $package_name"
[ "$deb_version" = "${version//-/\~}" ] || die "Debian package version $deb_version does not match $version"
case "$deb_architecture" in
  amd64) expected_architecture="x86_64" ;;
  arm64) expected_architecture="aarch64" ;;
  *) die "Unsupported Debian package architecture: $deb_architecture" ;;
esac
if [ -z "$architecture" ]; then
  architecture="$expected_architecture"
fi
case "$architecture" in
  amd64) architecture="x86_64" ;;
  arm64) architecture="aarch64" ;;
esac
case "$architecture" in
  x86_64|aarch64) ;;
  *) die "Unsupported RPM architecture: $architecture" ;;
esac
[ "$architecture" = "$expected_architecture" ] \
  || die "Debian package architecture $deb_architecture does not match $architecture"

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$script_dir/.." && pwd)"
spec="$root/packaging/linux/rpm/kassiber.spec"
license="$root/LICENSE"
for required in "$spec" "$license"; do
  [ -f "$required" ] || die "Required packaging input is missing: $required"
done

topdir="$(mktemp -d "${TMPDIR:-/tmp}/kassiber-desktop-rpm.XXXXXX")"
publish_temp=""
cleanup() {
  rm -rf "$topdir"
  if [ -n "$publish_temp" ] && [ -f "$publish_temp" ]; then
    rm -f "$publish_temp"
  fi
}
trap cleanup EXIT
mkdir -p "$topdir/BUILD" "$topdir/BUILDROOT" "$topdir/RPMS" \
  "$topdir/SOURCES" "$topdir/SPECS" "$topdir/SRPMS" "$topdir/payload"
dpkg-deb -x "$deb" "$topdir/payload"
for required_path in \
  usr/bin/kassiber \
  usr/bin/kassiber-ui \
  usr/lib/Kassiber \
  usr/share/applications/Kassiber.desktop; do
  [ -e "$topdir/payload/$required_path" ] \
    || die "Desktop payload is missing /$required_path"
done

tar_args=(--sort=name --owner=0 --group=0 --numeric-owner)
if [ -n "${SOURCE_DATE_EPOCH:-}" ]; then
  case "$SOURCE_DATE_EPOCH" in
    *[!0-9]*|"") die "SOURCE_DATE_EPOCH must be a non-negative integer" ;;
  esac
  tar_args+=(--mtime="@$SOURCE_DATE_EPOCH")
fi
# Ephemeral source tarball for rpmbuild's %prep step; fast gzip avoids wasting
# single-threaded compression on a scratch file that rpmbuild immediately unpacks.
tar "${tar_args[@]}" -C "$topdir/payload" -I 'gzip -1' -cf \
  "$topdir/SOURCES/kassiber-desktop-rootfs.tar.gz" .
install -m 0644 "$license" "$topdir/SOURCES/LICENSE"
rendered_spec="$topdir/SPECS/kassiber.spec"
{
  printf '%%global kassiber_version %s\n' "$rpm_version"
  printf '%%global kassiber_release %s\n' "$release"
  printf '%%global kassiber_arch %s\n' "$architecture"
  cat "$spec"
} > "$rendered_spec"

rpmbuild -bb \
  --define "_topdir $topdir" \
  "$rendered_spec"

built_rpm="$topdir/RPMS/$architecture/kassiber-$rpm_version-$release.$architecture.rpm"
[ -f "$built_rpm" ] || die "Expected RPM was not built: $built_rpm"
output_parent="$(dirname "$output")"
mkdir -p "$output_parent"
publish_temp="$(mktemp "$output_parent/.$(basename "$output").tmp.XXXXXX")"
install -m 0644 "$built_rpm" "$publish_temp"
if ! ln "$publish_temp" "$output"; then
  die "Output path appeared during RPM build: $output"
fi
rm -f "$publish_temp"
publish_temp=""
