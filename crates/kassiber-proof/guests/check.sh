#!/usr/bin/env bash
# Compares built proof programs with the pinned ones. A release signs the
# pinned list, so a program that differs must not ship.
set -euo pipefail
programs=${1:?expected the folder guests/build.sh wrote}
pinned="$(dirname "$0")/../../kassiber-verify/data/programs-v1.txt"
for name in report funds owned; do
  hash=$(sha256sum "$programs/$name.elf" | cut -d' ' -f1)
  if ! grep -qx "$name $hash" "$pinned"; then
    echo "The $name program differs from $pinned:" >&2
    echo "$name $hash" >&2
    exit 1
  fi
done
