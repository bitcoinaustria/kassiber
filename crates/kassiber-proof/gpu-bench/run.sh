#!/usr/bin/env bash
# Alternate fresh processes. Include driver shutdown in wall time.
set -euo pipefail
binary=${1:?pass the built report-gpu-bench executable}
export KASSIBER_NO_EGRESS=1 KASSIBER_TEST_NO_EGRESS=1
"$binary" parity
"$binary" parity32
echo "Checking a complete proof with portable 32-bit shaders before timing"
"$binary" gpu32
TIMEFORMAT='wall %3R seconds'
for mode in cpu gpu gpu cpu cpu gpu gpu cpu; do
    time "$binary" "$mode"
done
