#!/usr/bin/env bash
# Build from immutable objects without editing Cargo's checkout.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
out=${1:?expected a new directory}
rev=5464aee6244a9ce642bffe7a4aa4968a2c9587fb
url=https://www.github.com/a16z/jolt
# A different Jolt dependency could still point to this commit after an
# upgrade. Check the two packages the native build actually replaces.
awk -v pin="\"git+$url?rev=$rev#$rev\"" '
    { sub(/\r$/, "") }
    /^\[\[package\]\]/ { name = "" }
    /^name = / { name = $3 }
    /^source = / && $3 == pin { seen[name]++ }
    END { exit !(seen["\"jolt-program\""] == 1 && seen["\"jolt-kernels\""] == 1) }
' "$here/../Cargo.lock" || { echo "Native patches require Jolt $rev" >&2; exit 1; }
export GIT_NO_REPLACE_OBJECTS=1

# The benchmark can also supply its own checkout of exactly this revision.
if [[ -n ${2:-} ]]; then
    jolt=$2
else
    cargo_home=${CARGO_HOME:-$HOME/.cargo}
    if command -v cygpath >/dev/null 2>&1; then cargo_home=$(cygpath -u "$cargo_home"); fi
    jolt=
    for candidate in "$cargo_home"/git/checkouts/jolt-*/*; do
        if [[ -d "$candidate/.git" && $(git -C "$candidate" rev-parse HEAD) == "$rev" ]]; then
            jolt=$candidate
            break
        fi
    done
fi
if [[ -z "$jolt" || $(git -C "$jolt" rev-parse HEAD) != "$rev" ]]; then
    echo "Missing the pinned Jolt checkout $rev" >&2
    exit 1
fi

mkdir "$out"
git -C "$jolt" archive "$rev" Cargo.toml crates/jolt-program crates/jolt-kernels | tar -xf - -C "$out"
cd "$out"
for crate in program kernels; do
    mv "crates/jolt-$crate" "$crate"
    # Keep workspace inheritance explicit when Cargo discovers a path override.
    sed '1a\
workspace = ".."
' "$crate/Cargo.toml" > "$crate/host.toml"
    mv "$crate/host.toml" "$crate/Cargo.toml"
done
# The parity test compiles this pristine decoder alongside the patched one.
cp program/src/image/elf.rs upstream-elf.rs
git -C program apply --no-index "$here/image.patch"
git -C kernels apply --no-index "$here/bytecode.patch"

# Inherit exactly Jolt's dependency features. Resolve its sibling crates at
# the pinned git source, so Cargo still uses the original dependency graph.
{
    printf '[workspace]\nmembers = ["program", "kernels"]\nresolver = "2"\n'
    sed -n '/^\[workspace.lints.clippy\]/,$p' Cargo.toml |
        sed -E "s|path = \"\\./[^\"]+\"|git = \"$url\", rev = \"$rev\"|g"
} > host.toml
mv host.toml Cargo.toml
mkdir .cargo
printf 'paths = ["program", "kernels"]\n' > .cargo/config.toml
# WebAssembly only checks proofs. It needs the reader, never prover kernels.
printf 'paths = ["program"]\n' > .cargo/image.toml
