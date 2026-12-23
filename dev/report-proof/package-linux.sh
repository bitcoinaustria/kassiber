#!/usr/bin/env bash
# The signed manifest is a separate download. Including it in an archive
# whose digest it signs would create a circular dependency.
set -euo pipefail
cd "$(dirname "$0")/../.."
out=${1:?expected staging directory}
bin=${2:?expected the target release directory}
[[ "$(uname -sm)" = "Linux x86_64" ]]
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
for binary in kassiber kassiber-proof; do
    install -m755 "$bin/$binary" "$stage/$binary"
    scripts/check-linux-glibc-floor.sh --with-libstdcxx "$stage/$binary"
    scripts/check-no-test-tape.sh "$stage/$binary"
done
cp LICENSE THIRD_PARTY_LICENSES.md docs/reference/calculation-proofs.md "$stage/"
tar -C "$stage" --sort=name --mtime="@$(git show -s --format=%ct HEAD)" \
    --owner=0 --group=0 --numeric-owner -cf - \
    kassiber kassiber-proof LICENSE THIRD_PARTY_LICENSES.md calculation-proofs.md \
    | gzip -n >"$out/kassiber-proof-linux-x64.tar.gz"
