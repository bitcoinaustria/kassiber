#!/usr/bin/env bash
# Checks that the release key signed the pinned list of proof programs. The
# signature is built into every package, so it must be there before a release
# is built: docs/reference/release-signing.md#approving-the-proof-programs.
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
list=$root/crates/kassiber-verify/data/programs-v1.txt
[ -s "$list.sig" ] || { echo "Nobody has signed $list" >&2; exit 1; }
signers=$(mktemp)
trap 'rm -f "$signers"' EXIT
printf 'release@kassiber namespaces="kassiber-proof" %s\n' \
  "$(cut -d' ' -f1,2 "$root/packaging/release/kassiber-release.pub")" > "$signers"
ssh-keygen -Y verify -f "$signers" -I release@kassiber -n kassiber-proof -s "$list.sig" < "$list"
