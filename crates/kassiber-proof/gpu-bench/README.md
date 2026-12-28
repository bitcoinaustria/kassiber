# Measuring complete Jolt proofs on a GPU

For Linux with NVIDIA, start with the [upstream CUDA experiment](upstream/README.md).
It exercises Jolt's own kernels with the same PDF and recipient checks.
The portable wgpu experiment below is separate.

Use **synthetic data only**. This developer workspace builds an eight-row
proof benchmark and a pair of disposable helpers for a seven-transaction
PDF test. Neither ships with Kassiber. Never place the test helpers next
to an installed app. Their fixture check catches ordinary mistakes. It
does not protect a real ledger. Execution addresses, register values and
operands can reveal private inputs. Device memory lifetime, driver caches,
cancellation and failure handling still need review.

## Reproduce on Linux

Use the [proof toolchain and guest build](../../../docs/reference/kassiber-proof.md#building)
and a Jolt checkout at `5464aee6244a9ce642bffe7a4aa4968a2c9587fb`.
Set `JOLT` to that checkout and `KASSIBER_PROOF_PROGRAMS` to the absolute
directory with the matching report and funds ELF files. Run from the
repository root with the locked dependencies cached, a hardware Vulkan
adapter, Bash, Git, tar, sed, patch, jq and working symlinks.

```bash
set -eu
export KASSIBER_PROOF_PROGRAMS KASSIBER_NO_EGRESS=1
export RUSTFLAGS="-C target-cpu=native"
bench=$PWD/crates/kassiber-proof/gpu-bench
lab=$(mktemp -d)
"$bench/prepare.sh" "$JOLT" "$lab/work"

# Build a recipient with unchanged upstream Jolt in a separate workspace.
cargo build --manifest-path crates/kassiber-proof/Cargo.toml --release \
  --locked --offline --bin kassiber-proof --target-dir "$lab/checker"
checker=$lab/checker/release/kassiber-proof
"$checker" programs | cmp - crates/kassiber-verify/data/programs-v2.txt

# Both export helpers use the same local CPU improvements.
build_lab() {
  cargo build --manifest-path "$lab/work/Cargo.toml" --locked --offline \
    --release --target-dir "$lab/bench" "$@"
}
build_lab --bin export-bench
cp "$lab/bench/release/export-bench" "$lab/cpu"
build_lab --features gpu-export --bins
cp "$checker" "$lab/bench/release/"
binary=$lab/bench/release/report-gpu-bench
RAYON_NUM_THREADS=24 "$bench/run.sh" "$binary"
```

Preparation extracts the pinned source into a new workspace without
editing Cargo's checkout. It applies the [native host changes](../host/prepare.sh)
and adds a registry hook, a trace commitment hook and timers to Jolt's Akita prover. The pinned
release prover selects CPU implementations internally. The helper for
PDFs builds from a copy of the real helper entry point. Its `gpu-export`
feature requests the experimental kernels for proving only. The local
program list must match the pinned one. Release approval requires a
separate signature.

## Time the complete PDF export

With the same shell and a release CLI from this checkout, run

```bash
cargo build --locked --offline --release -p kassiber --bin kassiber \
  --target-dir "$lab/app"
"$bench/pdf.sh" "$lab/app/release/kassiber" "$checker" \
  "$lab/cpu" "$lab/bench/release/export-bench"
```

[`pdf.sh`](pdf.sh) creates an offline German book in a temporary directory
from [demo.csv](demo.csv). Each wait includes starting the CLI, rendering
the nine pages, making a fresh proof, checking it in a second process and
publishing the file. The CLI clears the helper environment, so shell Rayon
settings and a warm driver cache may affect the standalone test differently.

Outside that timer a separate recipient reopens the finished PDF **without
a QR**, checks the seven transactions, fees and three tax forms, and compares
the complete checked result with the first CPU export. A modified copy must
then fail verification. Both scripts alternate CPU, candidate, candidate,
CPU twice, each time in a fresh process. Only a complete series produces
the PDF medians.

To compare packaged CPU builds without a GPU, pass the two production
helpers instead. The optional fifth argument gives the control its matching
CLI when the helper protocol changed. Both builds must use the same guests
and support the same demo book. The example uses absolute paths to existing
builds and needs no GPU workspace.

```bash
crates/kassiber-proof/gpu-bench/pdf.sh "$new/kassiber" "$checker" \
  "$old/kassiber-proof" "$new/kassiber-proof" "$old/kassiber"
```

## Compare the offline browser verifier

Use the [browser build](../browser/build.sh) from each revision and a
synthetic PDF carrying a proof that both support. The following command
checks the complete returned JSON, changes a byte and requires both builds
to reject the modified copy.

```bash
node crates/kassiber-proof/gpu-bench/browser.mjs "$demo_pdf" "$old_web" "$new_web"
```

Each call starts a fresh WebAssembly instance in Node. Timings include
instantiation and verification, excluding module compilation and file I/O.
The reported memory is the module's linear memory after one check.

## What runs on the device

- **Stage 3** packs each cycle's instruction inputs and register data
  once into two buffers. Packing can overlap the commitments and earlier
  CPU stages. The GPU keeps the folded columns between rounds and sends
  partial sums back. The CPU takes over the small remaining table.
- **Stage 4** reuses the original buffers for register reads and writes.
  The first scan indexes 512-cycle tiles. Later rounds reuse the index
  and switch to dense register groups as the table shrinks. The CPU
  finishes the small tail and address rounds.
- **Stage 5** projects three sets of weights over RAM accesses and then
  folds them. Both passes reuse the same address column and table factors.

The CPU still runs the guest, constructs challenges, proves the remaining
relations, makes the masked opening and finishes the zero-knowledge proof.
Device and pipeline creation run concurrently with CPU work. Each stage
waits only for the pipeline it needs. Individual timers overlap. Use wall
time to include driver startup and shutdown. The two fixtures fit within
the benchmark's limit of 2²² cycles and 128 MiB per buffer binding.

`run.sh` first compares the GPU scans, returned columns and folds with the
CPU. `parity` selects 64-bit shader arithmetic when available. `parity32`
forces the portable 32-bit implementation. The script then makes a full
`gpu32` proof outside the timing series. The timed `cpu` and `gpu` modes
bind synthetic JSON, verify with the separate CPU helper and compare
every public output with the native calculation. These modes exclude
PDF rendering and publication.
Software adapters, missing passes, invalid proofs and mismatched results
fail the benchmark. There is no silent fallback to a CPU timing.

## Isolate the trace commitment

The default experiment runs stages 3–5 on the device. To measure just
the accumulation of Jolt's one-hot trace commitment, rebuild the two
benchmarks in the same lab and repeat the standalone and PDF checks.

```bash
build_lab --features gpu-commit-only --bins
RAYON_NUM_THREADS=24 "$bench/run.sh" "$binary"
"$bench/pdf.sh" "$lab/app/release/kassiber" "$checker" \
  "$lab/cpu" "$lab/bench/release/export-bench"
```

Use `--features gpu-export,gpu-commit` instead to run all four operations
together. The combined run needs enough memory for the instruction upload
while the device is also committing the trace. The isolated run compiles
only the commitment pipeline and skips the upload.

On adapters with `MAPPABLE_PRIMARY_BUFFERS`, the optional `host-visible`
feature requests host-visible storage for scan buffers larger than 16 MiB.
This keeps the large instruction and register tables from competing with
the commitment matrix for scarce device memory on the tested Vulkan
adapter. Placement depends on the driver and PCIe transfers can cost time.
The shaders still run on hardware without extra CPU readback.

```bash
build_lab --features gpu-export,gpu-commit,host-visible --bins
RAYON_NUM_THREADS=24 "$bench/run.sh" "$binary"
"$bench/pdf.sh" "$lab/app/release/kassiber" "$checker" \
  "$lab/cpu" "$lab/bench/release/export-bench"
```

Jolt supplies the original layout, public matrix, digit positions and
explicit zero masks. The benchmark supports the K=16, single inner digit
layout with whole blocks. It packs at most 4,096 rows per page and limits
each batch of packed positions and partial results to 16 MiB per buffer.
Only the final coefficients return to the CPU. Jolt still constructs the
rest of the commitment and makes the masked proof with fresh randomness.

Both parity modes compare against a scalar calculation for empty, padded,
multi-page and multi-rank examples. With the commitment enabled, `gpu32`
also asks Jolt to recompute the full commitment on the CPU. It compares
every coefficient before continuing with the device result. Timed runs
omit this duplicate sum. Every proof still needs the independent CPU check.

See [measurements and limitations](../../../docs/plan/25-minimal-disclosure.md#complete-hybrid-proof).

## Check the shaders without a GPU

The [offline check](src/shader_check.rs) uses the same WGSL sources as
the benchmark. It emits both word sizes for instructions, register tiles,
dense registers, RAM and trace commitment with explicit buffer bindings.
Use a new output directory with `spirv-val` from SPIRV-Tools and
Microsoft's `dxc` and `dxv` on the path.

```bash
build_lab --features shader-check --bin shader-check
"$lab/bench/release/shader-check" "$lab/shaders"
for shader in "$lab"/shaders/*.spv; do
  spirv-val --target-env vulkan1.1 "$shader"
done
for shader in "$lab"/shaders/*.hlsl; do
  dxc -T cs_6_2 -E main -Fo "$shader.dxil" "$shader"
  dxv "$shader.dxil"
done
```

The Vulkan target matters. The generic SPIR-V validator accepted an
explicit array stride on workgroup memory that the Vulkan rules reject
(VUID-StandaloneSpirv-None-10684). Each group now uses a separate slice
of a storage buffer and synchronizes its lanes with `storageBarrier`.
The generated `.metal` sources still need Apple's compiler. Translation
and bytecode validation cannot test a driver's execution or timing.

## Check one through four payment inputs

The optional [payment test](src/payment.rs) reuses the captured regtest
transactions and signatures. No wallet, node or current balance is involved.
Build the [payment guest and tables](../../../docs/reference/kassiber-proof-payment.md#performance)
in a disposable directory. Keep `KASSIBER_PAYMENT_DEMO` pointing to it. Return
to the repository root with the prepared `$lab` above. Each run replaces
only the sample answers in the demo directory.

```bash
export KASSIBER_BENCH_RUNS=2
for test in payment::benchmark gpu_payments; do
  cargo test --manifest-path "$lab/work/Cargo.toml" --locked --offline \
    --release --target-dir "$lab/bench" --features payment-draft \
    --test payment-gpu -- --ignored --exact "$test" --nocapture
  cargo test --manifest-path crates/kassiber-proof/Cargo.toml --locked \
    --offline --release --target-dir "$lab/checker" -p kassiber-proof \
    --features payment-draft --test payment_recipient -- \
    --ignored --exact recipient --nocapture
done
```

Both use the same test and fresh proof randomness. The GPU run checks
the device counters after **each** answer. Setup is timed separately.
One process handles the four cases, so later samples reuse the device.
The recipient executable has only the questions and public block window.
It rejects a different question, damaged data and trailing bytes.

To include the trace commitment and request host-visible scan tables,
change the lab command's features to `payment-draft,gpu-commit,host-visible`.
Keep the recipient command unchanged so it uses the ordinary CPU verifier.
