#!/usr/bin/env bash
# The same notices accompany every packaged desktop executable.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"
export LC_ALL=C
for file in *-LICENSE ../../assets/fonts/*-LICENSE.txt; do
  printf '=== %s ===\n\n' "${file##*/}"
  cat "$file"
  printf '\n\n'
done
