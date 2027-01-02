#!/usr/bin/env bash
# Build the signed CLI's USB backend. No runtime loading from Homebrew, no
# library-validation entitlement, and no PC/SC, NFC or network transports.
set -euo pipefail
prefix="${1:?supply an absolute install directory}"
[[ "$prefix" == /* && "$(uname -s)-$(uname -m)" == Darwin-arm64 ]] || exit 2
for tool in cmake pkg-config curl shasum perl make xcrun; do
  command -v "$tool" >/dev/null || { echo "Missing $tool for macOS USB support" >&2; exit 1; }
done
mkdir -p "$prefix"
work="$(mktemp -d "${TMPDIR:-/tmp}/kassiber-fido.XXXXXX")"
trap 'rm -rf "$work"' EXIT
cd "$work"
source_archive() {
  local name="$1" digest="$2" url="$3"
  curl --proto '=https' --proto-redir '=https' -fsSL --retry 3 "$url" -o "$name.tar.gz"
  printf '%s  %s.tar.gz\n' "$digest" "$name" | shasum -a 256 -c -
  mkdir "$name"
  tar -xzf "$name.tar.gz" -C "$name" --strip-components=1
}
source_archive cbor 95a7f0dd333fd1dce3e4f92691ca8be38227b27887599b21cd3c4f6d6a7abb10 \
  https://codeload.github.com/PJK/libcbor/tar.gz/refs/tags/v0.13.0
source_archive fido ace062d14a482ff9325410ff63d06c8b5fe87e79ebc18dda07add2bc0188c77f \
  https://codeload.github.com/Yubico/libfido2/tar.gz/refs/tags/1.17.0
# Same source and checksum as the workspace's locked openssl-src.
source_archive crypto 46eb8fb9fb3b61ce1c0f8a026c4c1a0714d3a9e138e7fbde78753ce2babc3846 \
  https://static.crates.io/crates/openssl-src/openssl-src-300.6.1+3.6.3.crate
export MACOSX_DEPLOYMENT_TARGET=13.0
jobs="${CARGO_BUILD_JOBS:-4}"
(
  cd crypto/openssl
  perl Configure darwin64-arm64-cc no-shared no-dso no-module no-tests \
    no-autoload-config no-engine no-sock --prefix="$prefix" --libdir=lib
  make -j"$jobs" build_generated
  make -j"$jobs" libcrypto.a exporters/libcrypto.pc
  mkdir -p "$prefix/lib/pkgconfig" "$prefix/include"
  cp libcrypto.a "$prefix/lib/"
  cp -R include/openssl "$prefix/include/"
  cp exporters/libcrypto.pc "$prefix/lib/pkgconfig/"
)
export PKG_CONFIG_PATH="$prefix/lib/pkgconfig:$(xcrun --show-sdk-path)/usr/lib/pkgconfig"
build_static() {
  local name="$1"
  shift
  cmake -S "$name" -B "$name-build" -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_INSTALL_PREFIX="$prefix" -DCMAKE_INSTALL_LIBDIR=lib \
    -DBUILD_SHARED_LIBS=OFF "$@"
  cmake --build "$name-build" --parallel "$jobs"
  cmake --install "$name-build"
}
build_static cbor -DWITH_EXAMPLES=OFF -DWITH_TESTS=OFF
build_static fido -DBUILD_STATIC_LIBS=ON -DBUILD_EXAMPLES=OFF -DBUILD_TESTS=OFF \
  -DBUILD_MANPAGES=OFF -DBUILD_TOOLS=OFF -DUSE_PCSC=OFF -DNFC_LINUX=OFF
for archive in crypto cbor fido2; do test -s "$prefix/lib/lib$archive.a"; done
