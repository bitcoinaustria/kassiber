#!/usr/bin/env bash
# Cargo includes absolute paths in -C metadata for crates outside the guest
# workspace. That changes symbol names and the linked image even after rustc
# remaps source paths. Give only our guest crates a stable disambiguator.
set -euo pipefail
args=("$@")
case "${CARGO_PKG_NAME:-}" in
    kassiber-ledger-guest|kassiber-tax-core|kassiber-tax-countries|kassiber-pydecimal|kassiber-verify)
        for i in "${!args[@]}"; do
            if [[ "${args[i]}" == metadata=* && "${args[i-1]}" == -C ]]; then
                args[i]="metadata=$CARGO_PKG_NAME-$CARGO_PKG_VERSION"
            fi
        done
        ;;
esac
exec "$RISC0_RUST/bin/rustc" "${args[@]}"
