#!/usr/bin/env bash
# Build the one-shot PDF helper in isolation, directly on Jolt's CUDA backend.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
proof=$(cd "$here/../.." && pwd)
jolt=${1:?pass the pinned Jolt source directory}
out=${2:?pass a new output directory}
rev=5464aee6244a9ce642bffe7a4aa4968a2c9587fb
export GIT_NO_REPLACE_OBJECTS=1
mkdir "$out"
"$proof/host/prepare.sh" "$out/host" "$jolt"
git -C "$jolt" archive "$rev" Cargo.toml crates/jolt-prover | tar -xf - -C "$out"
mv "$out/crates/jolt-prover" "$out/prover"
git -C "$out/prover" apply --no-index "$here/backend.patch"
sed -i '/^\[dev-dependencies\]/,$d' "$out/prover/Cargo.toml"
cp -R "$proof/src" "$proof/build.rs" "$out/"
ln -s "$proof/schedules" "$out/schedules"
cp "$here/cuda.rs" "$out/src/"
sed 's/kassiber_proof::Result/crate::Result/' "$here/../src/demo.rs" > "$out/src/demo.rs"
git -C "$out" apply --no-index "$here/adapter.patch"
# Inherit the real helper's dependencies, the host patches and Jolt's pin.
# No wgpu or replacement commitment implementation in this workspace.
mv "$out/Cargo.toml" "$out/jolt.toml"
{
    sed -e '/^members = /d' -e '/^\[workspace.dependencies\]/,/^$/d' \
        -e '/^\[dev-dependencies\]/,/^$/d' \
        -e 's/^name = "kassiber-proof"/name = "cuda-export"/' \
        -e "s|../kassiber-verify|$proof/../kassiber-verify|" \
        -e '/^\[features\]/a strict = []\ncontrol = []' \
        -e '/^\[dependencies\]/a jolt-kernels-cuda = { workspace = true, features = ["cuda", "akita", "zk"] }\ntracing.workspace = true\ntracing-subscriber.workspace = true' \
        -e "/^\\[dependencies\\]/a kassiber-tax-core = { path = \"$proof/../../tax-engine/core\" }" \
        "$proof/Cargo.toml"
    printf '\n[lib]\nname = "kassiber_proof"\n'
    printf '\n[patch."https://www.github.com/a16z/jolt"]\n'
    printf 'jolt-prover = { path = "prover" }\njolt-kernels = { path = "host/kernels" }\njolt-program = { path = "host/program" }\n'
    sed -n '/^\[workspace.lints.clippy\]/,$p' "$out/jolt.toml" |
        sed -E "s|path = \"\\./[^\"]+\"|git = \"https://www.github.com/a16z/jolt\", rev = \"$rev\"|g"
} > "$out/Cargo.toml"
cp "$here/Cargo.lock" "$out/Cargo.lock"
