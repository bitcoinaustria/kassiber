#!/usr/bin/env bash
# Only CLI and helper paths are arguments. Never open an existing book.
set -euo pipefail
umask 077
here=$(cd "$(dirname "$0")" && pwd)
cli=${1:?release kassiber binary}
checker=${2:?unmodified release kassiber-proof binary}
cpu=${3:?control helper}
candidate=${4:?candidate helper}
control_cli=${5:-$cli}
lab=$(mktemp -d)
lab=$(cd "$lab" && pwd -P)
trap 'rm -rf -- "$lab"' EXIT

export HOME=$lab/home XDG_DATA_HOME=$lab/data XDG_CONFIG_HOME=$lab/config
export XDG_STATE_HOME=$lab/xdg-state XDG_CACHE_HOME=$lab/cache TMPDIR=$lab/tmp
export KASSIBER_STATE_ROOT=$lab/state KASSIBER_RUST_TEST_OWNER_ROOT=$lab/owners
export KASSIBER_OFFLINE_PREFERENCE_FILE=$lab/offline.json KASSIBER_AGENT_ACCESS_FILE=$lab/agents.json
export KASSIBER_DISABLE_UPDATE_CHECK=1 KASSIBER_NO_EGRESS=1 TZ=UTC LC_ALL=C
# Product binaries refuse test-only settings.
unset KASSIBER_TEST_NO_EGRESS KASSIBER_PROOF_BIN
mkdir "$HOME" "$TMPDIR"

install_pair() {
    mkdir "$lab/$1"
    cp "$2" "$lab/$1/kassiber"
    cp "$3" "$lab/$1/kassiber-proof"
    "$lab/$1/kassiber-proof" programs | cmp - "$here/../../kassiber-verify/data/programs-v2.txt"
}
install_pair recipient "$cli" "$checker"
install_pair cpu "$control_cli" "$cpu"
install_pair candidate "$cli" "$candidate"
cd "$lab"

seed() {
    ./recipient/kassiber --machine --data-root "$PWD/book" "$@" | jq -e '.error == null' >/dev/null
}
seed init
seed workspaces create Demo
seed profiles create --workspace Demo --fiat-currency EUR --tax-country de Anna
seed wallets create --workspace Demo --profile Anna --label Savings --kind custom
seed wallets import-csv --workspace Demo --profile Anna --wallet Savings \
    --file "$here/demo.csv" --amount-includes-fee false
seed journals process

open_pdf() {
    # The worker takes the QR length first. Zero means no companion QR.
    { printf '\0\0\0\0'; cat "$1"; } | ./recipient/kassiber --verify-report-worker
}
TIMEFORMAT='%3R'
cpu_times=()
candidate_times=()
baseline=
run=0
for mode in cpu candidate candidate cpu cpu candidate candidate cpu; do
    run=$((run+1))
    file="$PWD/$run.pdf"
    printf '%d %s\n' "$run" "$mode"
    elapsed=$({
        time "./$mode/kassiber" --machine --data-root "$PWD/book" \
            reports export-pdf --file "$file" --proof |
            jq -e 'if .data.proof and .data.pages == 9 then true else error(.error.message) end' >/dev/null
    } 2>&1) || { echo "$elapsed" >&2; exit 1; }
    [[ $elapsed =~ ^[0-9]+\.[0-9]+$ ]] || { echo "$elapsed" >&2; exit 1; }
    printf '  export %s s\n' "$elapsed"
    if [[ $mode == cpu ]]; then cpu_times+=("$elapsed"); else candidate_times+=("$elapsed"); fi
    checked=$(open_pdf "$file" | jq -ceS '
        select(.claim.kind == "report" and .version == 2 and
          .checked.financial_rows.transactions == 7 and .checked.fees == "1.47" and
          (.checked.forms | length) == 3) | .checked')
    if [[ -z "$baseline" ]]; then baseline=$checked; fi
    [[ "$checked" == "$baseline" ]]
    # Change one byte without removing the embedded proof or the PDF header.
    printf '0' | dd of="$file" bs=1 seek=10 conv=notrunc 2>/dev/null
    open_pdf "$file" | jq -e '.invalid == true' >/dev/null
    echo "  matched the CPU report and rejected the altered PDF"
done

median() {
    printf '%s\n' "$@" | sort -n | awk 'NR == 2 { lo = $1 } NR == 3 { printf "%.4f", (lo + $1) / 2 }'
}
printf 'Median seconds per export   CPU %s   candidate %s\n' \
    "$(median "${cpu_times[@]}")" "$(median "${candidate_times[@]}")"
