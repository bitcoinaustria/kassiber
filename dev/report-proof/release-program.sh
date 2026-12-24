#!/usr/bin/env bash
# Produce a release asset using the exact guest built from this checkout.
# The existing release manifest signs both its name (full commit) and contents.
set -euo pipefail
cd "$(dirname "$0")/../.."
: "${RISC0_RUST:?set RISC0_RUST to the extracted risc0/rust r0.1.97.0}"
: "${CARGO_TARGET_DIR:?set an absolute CARGO_TARGET_DIR}"
[[ "$CARGO_TARGET_DIR" = /* ]]
output=${1:?expected staging directory}
commit=$(git rev-parse --verify HEAD)
[[ "$commit" =~ ^[0-9a-f]{40}$ ]]
dev/report-proof/guest/build.sh
guest="$CARGO_TARGET_DIR/riscv32im-risc0-zkvm-elf/release/kassiber-ledger-guest"
record=$(cargo run --quiet --locked --release --no-default-features --manifest-path dev/report-proof/prover/Cargo.toml -- record "$guest")
pin=$(cat crates/kassiber-verify/src/ledger-image.txt)
[[ "$pin" =~ ^[0-9a-f]{64}$ ]]
if [[ "$record" != $'KLEDGER1\n'"$pin" ]]; then
    echo "Calculation image changed. Review the engine and rebuild the verification fixture before release." >&2
    printf 'Pinned image: %s\nBuilt record: %s\n' "$pin" "$record" >&2
    exit 1
fi
verified=$("$CARGO_TARGET_DIR/release/kassiber-ledger-prover" verify crates/kassiber-verify/testdata/export-current.kproof crates/kassiber-verify/testdata/export.csv)
[[ "$verified" == *"\"image\":\"$pin\""* ]] || { echo "Test receipt is for a different program" >&2; exit 1; }
mkdir -p "$output"
printf '%s\n' "$record" >"$output/kassiber-ledger-v1-$commit.txt"
cp "$guest" "$output/kassiber-calculation.elf"
