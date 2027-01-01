#!/usr/bin/env bash
# Builds `kassiber-proof`, the program that makes and checks Kassiber Proofs.
# It ships beside `kassiber` and is found there.
set -euo pipefail
export LC_ALL=C

usage() {
  cat >&2 <<'EOF'
Usage: scripts/build-proof.sh --target TRIPLE --programs DIR --output DIR
                              [--glibc-floor VERSION]

  --programs DIR  The proof programs from crates/kassiber-proof/guests/build.sh.
                  They must match the pinned list the release signs.
  --glibc-floor V Accept a Linux program up to glibc V (default 2.35). Anything
                  above is for local use only.
EOF
}

target="" programs="" output="" glibc_floor="2.35"
while [ "$#" -gt 0 ]; do
  case "$1" in
    --target) target="${2:-}"; shift 2 ;;
    --programs) programs="${2:-}"; shift 2 ;;
    --output) output="${2:-}"; shift 2 ;;
    --glibc-floor) glibc_floor="${2:-}"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "Unknown argument: $1" >&2; usage; exit 2 ;;
  esac
done
[ -n "$target" ] && [ -n "$programs" ] && [ -n "$output" ] || { usage; exit 2; }
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
mkdir -p "$output"
output="$(cd "$output" && pwd)"
programs="$(cd "$programs" && pwd)"
cd "$ROOT"
bash crates/kassiber-proof/guests/check.sh "$programs"

exe_ext=""
native="$programs"
if command -v cygpath >/dev/null 2>&1; then native="$(cygpath -am "$programs")"; fi
case "$target" in *-windows-*) exe_ext=".exe" ;; esac
# Apply the native CPU optimizations to fresh copies of the locked sources.
# The guest build uses neither override. The browser uses only the ELF reader.
manifest=crates/kassiber-proof/Cargo.toml
cargo fetch --locked --manifest-path "$manifest" --target "$target"
target_dir="${CARGO_TARGET_DIR:-$ROOT/crates/kassiber-proof/target}"
if command -v cygpath >/dev/null 2>&1; then target_dir="$(cygpath -u "$target_dir")"; fi
mkdir -p "$target_dir"
target_dir=$(cd "$target_dir" && pwd -P)
# Cargo hashes local dependency paths before rustc remaps source names.
# Use a stable directory per target. Never reuse or remove a directory
# that another invocation owns.
work="$target_dir/kassiber-jolt-${target//[^a-zA-Z0-9._-]/_}"
if ! mkdir "$work"; then
  echo "Cannot reserve $work. Use a separate CARGO_TARGET_DIR for concurrent builds." >&2
  exit 1
fi
trap 'rm -rf -- "$work"' EXIT
bash crates/kassiber-proof/host/prepare.sh "$work/host"
config="$work/host/.cargo/config.toml"
packages=$(cargo --config "$config" tree --locked --offline --manifest-path "$manifest" \
  --target "$target" --depth 0 -p jolt-program -p jolt-kernels)
for crate in jolt-program jolt-kernels; do
  grep -F "$crate v" <<<"$packages" | tr '\\' '/' | grep -F "${work##*/}/host/${crate#jolt-})" >/dev/null || {
    echo "Missing native source override for $crate" >&2
    exit 1
  }
done
# Keep the local source directory out of panic locations. Use the same
# encoded flags as the CLI build so paths with spaces stay a single argument.
native_path() {
  if command -v cygpath >/dev/null 2>&1; then cygpath -w "$1"; else printf '%s' "$1"; fi
}
sep=$'\x1f'
flags=${CARGO_ENCODED_RUSTFLAGS-}
if [[ -z ${CARGO_ENCODED_RUSTFLAGS+set} && -n ${RUSTFLAGS:-} ]]; then
  IFS=' ' read -r -a caller <<< "$RUSTFLAGS"
  for flag in ${caller[@]+"${caller[@]}"}; do
    flags="${flags:+$flags$sep}$flag"
  done
fi
if [[ -n $exe_ext ]]; then flags="${flags:+$flags$sep}-Ctarget-feature=+crt-static"; fi
for flag in "--remap-path-prefix=$(native_path "$ROOT")=/kassiber" \
            "--remap-path-prefix=$(native_path "${CARGO_HOME:-$HOME/.cargo}")=/cargo" \
            "--remap-path-prefix=$(native_path "$work/host")=/jolt-host"; do
  flags="${flags:+$flags$sep}$flag"
done
KASSIBER_PROOF_PROGRAMS="$native" CARGO_ENCODED_RUSTFLAGS="$flags" \
  cargo --config "$config" build --release --locked --offline \
  --manifest-path "$manifest" --bin kassiber-proof --target "$target"
binary="$output/kassiber-proof$exe_ext"
cp "$target_dir/$target/release/kassiber-proof$exe_ext" "$binary"
chmod 755 "$binary"
case "$target" in
  *-linux-*) scripts/check-linux-glibc-floor.sh "$binary" "$glibc_floor" ;;
  *-apple-*) /usr/bin/codesign --force --sign - --identifier kassiber-proof "$binary" ;;
esac
# The program must know the very list the release signs.
bash crates/kassiber-proof/guests/check.sh --helper "$binary"
echo "built $binary"
