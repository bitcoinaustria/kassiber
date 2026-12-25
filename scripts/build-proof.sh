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
case "$target" in
  *-windows-*) exe_ext=".exe"; export RUSTFLAGS="-Ctarget-feature=+crt-static" ;;
esac
KASSIBER_PROOF_PROGRAMS="$native" cargo build --release --locked \
  --manifest-path crates/kassiber-proof/Cargo.toml --bin kassiber-proof --target "$target"
target_dir="${CARGO_TARGET_DIR:-$ROOT/crates/kassiber-proof/target}"
if command -v cygpath >/dev/null 2>&1; then target_dir="$(cygpath -u "$target_dir")"; fi
binary="$output/kassiber-proof$exe_ext"
cp "$target_dir/$target/release/kassiber-proof$exe_ext" "$binary"
chmod 755 "$binary"
case "$target" in
  *-linux-*) scripts/check-linux-glibc-floor.sh "$binary" "$glibc_floor" ;;
  *-apple-*) /usr/bin/codesign --force --sign - --identifier kassiber-proof "$binary" ;;
esac
# The program must know the very list the release signs.
"$binary" programs | tr -d '\r' | cmp - crates/kassiber-verify/data/programs-v1.txt
echo "built $binary"
