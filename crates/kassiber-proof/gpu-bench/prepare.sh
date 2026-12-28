#!/usr/bin/env bash
# Build in a fresh directory without modifying Cargo's source cache or the release workspace.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../../.." && pwd)
jolt=${1:?pass the pinned Jolt source directory}
out=${2:?pass a new output directory}
rev=5464aee6244a9ce642bffe7a4aa4968a2c9587fb
export GIT_NO_REPLACE_OBJECTS=1
[[ $(git -C "$jolt" rev-parse HEAD) == "$rev" ]]
mkdir "$out"
"$here/../host/prepare.sh" "$out/host" "$jolt"
ln -s "$repo" "$out/repo"
ln -s "$here/src" "$out/src"
mkdir "$out/prover"
git -C "$jolt" archive "$rev" Cargo.toml crates/jolt-prover | tar -x -C "$out/prover"
mv "$out/prover/crates/jolt-prover/src" "$out/prover/src"
# Keep dependency identities identical to those in the release build.
{
    sed "s@repo/@$repo/@g" "$here/Cargo.toml.in"
    sed -n '/^\[patch.crates-io\]/,$p' "$here/../Cargo.toml"
    sed -n '/^\[workspace.lints.clippy\]/,$p' "$out/prover/Cargo.toml" |
        sed -E "s|path = \"\\./[^\"]+\"|git = \"https://www.github.com/a16z/jolt\", rev = \"$rev\"|g"
} > "$out/Cargo.toml"
sed '/^\[dev-dependencies\]/,$d' "$out/prover/crates/jolt-prover/Cargo.toml" > "$out/prover/Cargo.toml"
patch -d "$out/prover" -p1 < "$here/registry.patch"
mkdir "$out/trace"
git -C "$jolt" archive "$rev":crates/jolt-akita | tar -x -C "$out/trace"
sed -E "/^\[dev-dependencies\]/,\$d; s|path = \"\.\./[^\"]+\"|git = \"https://www.github.com/a16z/jolt\", rev = \"$rev\"|g" \
    "$out/trace/Cargo.toml" > "$out/trace/pinned.toml"
mv "$out/trace/pinned.toml" "$out/trace/Cargo.toml"
patch -d "$out/trace" -p1 < "$here/commit.patch"
cp "$here/../src/main.rs" "$out/export.rs"
patch -d "$out" -p1 < "$here/export.patch"
cp "$here/Cargo.lock" "$out/Cargo.lock"
