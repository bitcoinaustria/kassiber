#!/usr/bin/env bash
# Run a command in the pinned Linux release build environment
# (packaging/reproducible/Dockerfile), with this checkout at /kassiber:
#
#   scripts/release-container.sh scripts/build-rust-cli.sh --target x86_64-unknown-linux-gnu ...
#   scripts/release-container.sh scripts/build-desktop-release.sh
#
# Release CI builds the Linux binaries this way and scripts/reproduce.sh
# rebuilds them the same way. The fixed paths are what make the bytes match on
# another machine: inside the container the checkout is always /kassiber,
# Cargo's registry always /cargo, and the target directories are the default
# ones under /kassiber. Outputs land in the checkout as with a plain build.
#
# The container has no Git, so the commit inputs come from the host:
# SOURCE_DATE_EPOCH (commit time, unless already set) and KASSIBER_COMMIT (the
# desktop's commit stamp, exactly seven characters, because `git rev-parse
# --short` grows in a clone where seven are ambiguous).
#
# Needs Docker or Podman (KASSIBER_CONTAINER_ENGINE picks one). The registry
# cache lives in target/release-container-cargo.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

usage() { sed -n '2,20p' "$0" | sed 's/^# \{0,1\}//'; }
case "${1:-}" in
  "") usage >&2; exit 2 ;;
  -h|--help) usage; exit 0 ;;
esac

engine="${KASSIBER_CONTAINER_ENGINE:-}"
if [ -z "$engine" ]; then
  if command -v docker >/dev/null 2>&1; then engine=docker
  elif command -v podman >/dev/null 2>&1; then engine=podman
  else echo "release-container.sh needs docker or podman" >&2; exit 1
  fi
fi

rust_version="$(sed -n 's/^channel *= *"\([^"]*\)".*/\1/p' rust-toolchain.toml)"
[ -n "$rust_version" ] || { echo "rust-toolchain.toml names no channel" >&2; exit 1; }
dockerfile=packaging/reproducible/Dockerfile
tag="kassiber-release-build:$(cat "$dockerfile" rust-toolchain.toml | sha256sum | cut -c1-16)"
if ! "$engine" image inspect "$tag" >/dev/null 2>&1; then
  "$engine" build --build-arg "RUST_VERSION=$rust_version" -t "$tag" \
    -f "$dockerfile" packaging/reproducible >&2
fi

commit="$(git rev-parse HEAD)"
if [ -z "${SOURCE_DATE_EPOCH:-}" ]; then
  SOURCE_DATE_EPOCH="$(git show -s --format=%ct "$commit")"
fi
cargo_cache="$ROOT/target/release-container-cargo"
mkdir -p "$cargo_cache"

# Same user as the host, so the outputs belong to whoever ran this. Rootless
# Docker already maps the container's root to the caller (another uid would
# land on a subordinate id that cannot write the checkout); Podman keeps the
# caller's id with keep-id.
user_args=(--user "$(id -u):$(id -g)")
if [ "$engine" = podman ]; then
  user_args=(--userns=keep-id)
elif "$engine" info -f '{{.SecurityOptions}}' 2>/dev/null | grep -q 'name=rootless'; then
  user_args=()
fi

exec "$engine" run --rm ${user_args[@]+"${user_args[@]}"} \
  -e HOME=/tmp \
  -e CARGO_HOME=/cargo \
  -e SOURCE_DATE_EPOCH="$SOURCE_DATE_EPOCH" \
  -e KASSIBER_COMMIT="$(printf '%s' "$commit" | cut -c1-7)" \
  -v "$ROOT:/kassiber" \
  -v "$cargo_cache:/cargo" \
  -w /kassiber \
  "$tag" "$@"
