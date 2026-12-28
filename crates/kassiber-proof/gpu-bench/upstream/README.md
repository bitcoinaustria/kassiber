# Testing Jolt's CUDA prover on a complete report

Use only the synthetic seven-transaction PDF fixture. The guard checks its
shape and amounts to catch an accidental installation. It cannot recognize
all private ledgers. The driver can see witness data, and timing can depend
on the witness. Never install these helpers or use a real book. Nothing in
this directory is part of the shipping helper, verifier or desktop.

## Proposed Jolt change

[backend.patch](backend.patch) adds one entry point to
[Jolt's masked Akita prover](https://github.com/a16z/jolt/blob/5464aee6244a9ce642bffe7a4aa4968a2c9587fb/crates/jolt-prover/src/akita/zk/prove.rs).
Check the patch from the root of that exact Jolt checkout with
`git apply --check --directory=crates/jolt-prover /absolute/path/to/backend.patch`.
The patch is a local contribution candidate.

- Existing callers of `zk::prove` get the same optimized CPU registry.
- `zk::prove_with_backend` accepts a closure, for example
  `|registry| device.install(registry)`. Each fresh-coin retry constructs
  a new registry and calls the closure before attaching the witness.
  The caller owns the device. Jolt gains no global state or new dependency.
- The guest, report claims, schedules, random source, proof encoding and
  verifier stay the same. The backend is trusted prover code with access
  to private inputs. The verifier never selects or loads a device.

[adapter.patch](adapter.patch) connects the disposable copy of Kassiber's
helper to that API. Both builds use the release host patches. Neither uses
wgpu, the portable benchmark's registry patch or its commitment patch.
Jolt's [CUDA backend](https://github.com/a16z/jolt/blob/5464aee6244a9ce642bffe7a4aa4968a2c9587fb/book/src/dev/cuda.md)
accelerates selected sumcheck operations. Akita commitments, openings,
the Whiteout tail and independent verification still use the CPU.

## Reproduce

Use the [proof build](../../../../docs/reference/kassiber-proof.md#building)
and the locked dependencies in the local Cargo cache. Set absolute paths
for `JOLT` (the checkout above), `KASSIBER_PROOF_PROGRAMS` (the built
guests), `CLI` (the release Kassiber CLI) and `CUDA_PATH` (the CUDA
Toolkit). Use Linux, Bash, GNU coreutils and sed, Git, tar, jq, an NVIDIA
driver with stream-ordered memory pools, and compute capability 7.5 or
newer. The example uses an RTX 3090 and nvcc 13.2. Set the architecture
to match the card. From the Kassiber repository root run

```bash
set -euo pipefail
export KASSIBER_NO_EGRESS=1 KASSIBER_PROOF_PROGRAMS CUDA_PATH
export RUSTFLAGS="-C target-cpu=native" NVCC="$CUDA_PATH/bin/nvcc" JOLT_CUDA_ARCHS=86
here=$PWD/crates/kassiber-proof/gpu-bench/upstream
lab=$(mktemp -d)
"$here/prepare.sh" "$JOLT" "$lab/work"
cargo build --manifest-path crates/kassiber-proof/Cargo.toml --release \
  --locked --offline --bin kassiber-proof --target-dir "$lab/checker"
checker=$lab/checker/release/kassiber-proof
for mode in default control strict; do
  cargo test --manifest-path "$lab/work/Cargo.toml" --release --locked \
    --offline --target-dir "$lab/build" --lib --features "$mode" count_only_selected
  cargo build --manifest-path "$lab/work/Cargo.toml" --release --locked \
    --offline --target-dir "$lab/build" --bin cuda-export --features "$mode"
  cp "$lab/build/release/cuda-export" "$lab/$mode"
done
"$here/pdf.sh" "$CLI" "$checker" "$lab/control" "$lab/default"
# Run separately when enough device memory is available.
"$here/pdf.sh" "$CLI" "$checker" "$lab/control" "$lab/strict"
```

The [runner](pdf.sh) passes only aggregate dispatch counts to the
terminal. The [paired export test](../pdf.sh) creates an isolated demo
book and alternates fresh CPU and candidate processes in ABBA order twice.
The timer covers the export through publication. A separate CPU recipient
checks the entire claim against the control and rejects an edited PDF
outside the timer. No proof bytes need to be identical.

- `control` calls the original entry point and requires zero CUDA selections.
- `default` reserves 192 MiB at admission and lets Jolt decline
  individual operations. It fails if no CUDA implementation was selected.
- `strict` also fails when any supported operation declines. Even this
  mode has CPU work. A refusal is a failed export, never a timing sample.

The optional fifth argument to `pdf.sh` selects a CUDA ordinal (default 0).
The CLI clears its helper's environment. Only the test wrapper sets
`CUDA_VISIBLE_DEVICES` so both modes see the same card. Jolt can fail
during initialization before it consults the reserve. A trial with a
32 MiB reserve also exhausted memory during proving. Keep that setting
out of the benchmark. Record the device, available memory, reserve and
counts with each set of results.

The counts come from Jolt's recorded implementation types and decline
events. They describe kernel selections across attempts, including hybrid
scanners. They do not measure GPU time, instructions or hardware launches.
Recheck those field names and the fixture guard when updating Jolt.
