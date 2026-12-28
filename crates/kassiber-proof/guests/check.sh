#!/usr/bin/env bash
# Compares built proof programs with the pinned ones. The release key signs the
# pinned list, so a program that differs must not ship. With --write as the
# second argument it pins the given programs instead. That removes the old
# signature, because it covers another list. With --helper, compare the
# built or downloaded helper's complete list to the same pinned file.
set -euo pipefail
pinned="$(dirname "$0")/../../kassiber-verify/data/programs-v2.txt"
if [ "${1:-}" = --helper ]; then
  "${2:?expected the helper binary}" programs | tr -d '\r' | cmp - "$pinned"
  exit 0
fi
programs=${1:?expected the folder guests/build.sh wrote}
for name in report funds; do
  hash=$(sha256sum "$programs/$name.elf" | cut -d' ' -f1)
  if [ "${2:-}" = --write ]; then
    sed -i.bak "s/^$name .*/$name $hash/" "$pinned" && rm "$pinned.bak"
  elif ! grep -qx "$name $hash" "$pinned"; then
    echo "The $name program differs from $pinned:" >&2
    echo "$name $hash" >&2
    exit 1
  fi
done
if [ "${2:-}" = --write ]; then
  : > "$pinned.sig"
fi
