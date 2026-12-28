# 25. Minimal disclosure

**Goal** — Give people a way to answer a financial question without giving
the recipient a permanent copy of the records behind it.

**Current direction for Bitcoin.** Start with historical facts. A merchant
already knows an invoice address and its minimum. Someone who quotes a
public transaction ID may have copied it from a block explorer. Can they
also produce fresh signatures for the keys behind every input?

The [regtest payment experiment](../reference/kassiber-proof-payment.md)
checks that question with Jolt. It works offline with ordinary Bitcoin
transactions, a Merkle branch, headers and external message signatures.
It needs no change to wallet servers and no proof of today's unspent set.
The draft covers one through four inputs and one qualifying output.
Each distinct input key must sign the same question. Several people
can cooperate, so even complete coverage cannot identify a sole payer.
Anyone who knows the invoice script may find the transaction on the
public chain.

The earlier [holdings draft](../reference/kassiber-proof-disclosure.md)
and [cost experiments](#can-this-feel-instant) remain research. Even a
perfect balance snapshot cannot reserve funds. No new sync behavior is
enabled. [Report proofs](../reference/kassiber-proof.md) remain a separate
way to check a document the sender wants to share in full.

## What the two people do

1. **Agree on one question.** A recipient selects a block range and a
   minimum, adds a fresh challenge and shares the request. For a payment
   the request specifies the agreed invoice destination. There is no
   callback or automatic response.
2. **Review locally.** Show the precise claim, every public field, the
   evidence source, its age and what the recipient could infer. Opening a
   request only displays it. The user decides whether to select evidence and
   ask an external wallet to sign a message. Kassiber stays watch-only.
3. **Choose whether to share.** Preview the final answer, including metadata.
   A failed check, cancellation or refusal produces no response. The user
   chooses the channel and sends the file themselves. No automatic reply,
   upload, callback or AI disclosure. No fallback to a detailed report.
4. **Verify offline.** The recipient checks their original question, the
   proof, the program they trust and the source of the block reference. Show each
   result separately and say precisely what follows. An unknown source
   leaves the claim about actual funds unresolved even if the math checks out.

Every answer stands alone. No account, required identity, report registry,
tracking of counterparties, annual chain, tax enforcement or continuous
monitoring. A recipient can keep or forward an answer. A fresh request
limits reuse across requests, and cannot retract a file already shared.

## Privacy is a property of the whole exchange

- Prefer a common rounded threshold. Asking repeatedly at different levels
  can narrow a balance. Warn about this before sharing. Never automate a
  series of questions or send a negative answer.
- Use public snapshots that both parties can independently reproduce.
  A custom set containing a single known coin could identify the sender's
  coin. Refuse unrecognized roots before consulting a wallet. Build paths
  locally, since asking a public service for an individual path reveals the
  outpoint.
- Leave out stable wallet identifiers, hashes of private books or selections,
  filenames with names, hidden PDF content and unnecessary timestamps.
  Challenges and unusual thresholds can act as tags. File size, delivery
  channel and timing may also link answers. Test these separately from the
  proof mathematics.
- Start with a file containing just the answer. A future human-readable
  wrapper must agree with the verified bytes and disclose nothing extra.
  A QR can open an offline-capable checker. The answer travels in the file.

## What earns trust

An open format lets a recipient choose their own verifier. Publish versioned
claim definitions, byte encodings, public examples, refusal cases and
reproducible programs under the [project license](../../LICENSE). Independent
implementations should interoperate without permission, fees or access to a
Kassiber service. Treat an incompatible change as a new version. Keep older
statements tied to their original meaning.

Jolt with Akita lets the recipient check a computation without a trusted
setup. The recipient still chooses which computation and evidence to trust.
A release signature can identify a reviewed program. It cannot certify the
origin of private records or identify the app that ran it. A Bitcoin block
header commits to transactions in that block. It provides no commitment to
the entire set of outputs still unspent at that height.

## Can proofs be included by default?

The goal is to make a checked proof a routine part of an eligible final
report. Aim for one second and use two seconds as the target upper bound
from the export request to a checked file, including the first export
after launch. Also time the same export without a proof to separate the
cost of the proof from other work. [Current exports](../reference/kassiber-proof.md#making-one)
still require an explicit request.

### Local wgpu experiment

The standalone experiment used wgpu 30.0.2 and the same Jolt revision as
Kassiber (`5464aee`). One WGSL compute shader implemented the dense
polynomial bind from Jolt's `jolt-poly/src/dense.rs` with 32-bit integers.
It took pairs of values from two halves of a vector and computed
`lo + r * (hi - lo)` in Akita's 128-bit field. The starting vector held
2^20 synthetic elements (16 MiB). Each round halves the vector.

On Linux, two RTX 3090s tested separately via Vulkan produced the same
output bytes as Jolt's Rust field operations. Checks included zero, one,
word boundaries and values near the modulus. Naga emitted Metal and HLSL
source with explicit buffer bindings. Actual compilation and execution
on Apple, AMD and Intel hardware and under Windows remain untested.
The experiment used no wallet data and changed no proof program.

The test separates GPU startup, transfers and computation. One round
returns 8 MiB to the host. Twelve return only 4 KiB. The batched case
supplies the scalars up front. A real prover may need a result to
derive the next scalar. A separate run reads 16 bytes after each
intermediate round to measure the synchronization cost alone.
All timings exclude the comparison with the CPU result.

On a busy 24-core Threadripper 3960X, medians of 11 samples per adapter
were as follows. The CPU column uses 24 Rayon workers. The two rows for
each workload are separate runs with varying host load.

| Rounds | Adapter | CPU | GPU including transfers | GPU with data already on device, no readback | GPU including intermediate reads |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 0 | 9.28 ms | 11.30 ms | 0.19 ms | — |
| 1 | 1 | 5.65 ms | 9.41 ms | 0.82 ms | — |
| 12 | 0 | 12.98 ms | 3.86 ms | 0.84 ms | 3.09 ms |
| 12 | 1 | 8.13 ms | 4.57 ms | 1.34 ms | 5.23 ms |

Device initialization alone took 518 and 390 ms in these processes.
The single round lost time once transfers were included. The larger batch
benefited from transferring a much smaller result. The host was too busy
to attribute small differences to the cards or synchronization. This
first study measured the shader in isolation.

Separately, three CPU runs of the locally pinned report guest through
`kassiber_verify::helper::prove` took 12.31, 13.59 and 13.99 seconds
including the independent checker on the same busy machine. The synthetic
eight-row `generic-holding-period-30-days-fifo` ledger used one closing
month, no observations, no quotes and no country schedule. Both the
totals and the digest of the financial rows matched native Rust. The
timer excludes book preparation, PDF rendering and publication. This
is a different workload from the regtest payment and the shader test.
Repeat on idle hardware before estimating any end-to-end speedup.

### Sharing the desktop GPU or starting a helper early

The [desktop](../../crates/kassiber-desktop/src/main.rs) can already use
the renderer's device for its transaction graph. Rune's `wgpu` interface
at `974a6c1` is its own implementation. A standalone experiment ran the
same calculation through Rune on Linux with Vulkan and an RTX 3090.
Spelling out the WGSL vector type was necessary for Rune's compiler.
Boundary cases and output bytes agreed with Jolt. With the data on the
device, twelve rounds took a median 0.48 ms over 11 samples. Including
upload and readback raised that to 22.52 ms. Moving one calculation at
a time could easily slow the prover down.

To test contention, one thread submitted a 1080p offscreen clear about
every 16 ms. A worker used either that same device and queue or a separate
process on the same adapter. It repeatedly uploaded 16 MiB and dispatched
once, or issued groups of 64 dispatches with the input already on the GPU.
Each cell gives the 95th percentile of the time from submitting the clear
to its completion in two runs of 60 samples each.

| Concurrent work | Shared device, worker thread | Separate process |
| --- | ---: | ---: |
| Upload and compute | 13.57 / 8.44 ms | 0.22 / 2.34 ms |
| Compute with resident data | 2.21 / 7.86 ms | 1.14 / 3.45 ms |

This measures queue and host delays. It excludes drawing the app and
presenting a frame. Idle samples also varied with host load. Both
processes still compete for the same hardware.

With the parent holding a device open, eight fresh processes with a
cleared environment took 430–453 ms each from launch through a checked
synthetic dispatch. Closing the pipe while one waited for input ended it
cleanly. The other seven ran another checked dispatch and exited. Allow
time for shutdown too. From sending the signal through process exit took
107–146 ms in those seven runs.

### How much startup could fit inside an export?

Three full PDF exports used the seven-transaction German test book from
[verify_qr.rs](../../crates/kassiber/tests/black_box/verify_qr.rs). The
debug CLI called the optimized CPU helper with the locally pinned report program.
Each nine-page export completed with its proof and independent check.
Timings in seconds include CLI startup and publication.

| Run | Before prover starts | Prover start to checker start | Checker start to finish | Total | Without proof |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 3.48 | 9.79 | 1.96 | 15.23 | 2.55 |
| 2 | 3.11 | 16.17 | 1.94 | 21.22 | 2.56 |
| 3 | 3.24 | 21.86 | 1.81 | 26.91 | 2.56 |

These intervals include work around the helper calls. A separate run
timing the processes individually took 14.21 s to prove and 1.85 s to
check. Limiting Rayon to 24 workers gave 16.78 and 19.30 s to prove in
two more runs. Load varied too much to recommend a worker count.

The time before proving is an upper bound on the overlap available.
A release desktop with a book already open may prepare the report much
faster. Starting a helper at export time could hide part or all of GPU
startup in these samples. This is an estimate from separate experiments.
The current CPU export pays no GPU startup cost to recover. Proving
alone exceeded the whole time budget on this host.

### Starting the CPU helper during rendering

The CLI and desktop now start a fresh helper for a requested report proof
after the initial readiness and destination checks. Only the name `report`
goes over the pipe at this point. The CPU helper preprocesses the public
program while the app renders the file. The statement and ledger follow
only after comparing the file with the local calculation. A failed render
or cancellation drops the helper. Funds proofs keep their previous timing.

The same German demo book produced nine-page PDFs with the debug CLI and
a native-optimized release helper. Two local timing wrappers launched the
same helper either on receipt of the name or once all inputs were ready.
Both forwarded the same frames, timed the independent checker and recorded
timestamps only. Two groups ran in delayed, early, early, delayed order.
The times below include process startup and publication.

| CPU export | Four wall times in seconds | Median |
| --- | --- | ---: |
| Without proof | 1.530, 1.581, 1.574, 1.582 | 1.58 s |
| Delayed start | 10.415, 11.879, 10.215, 9.944 | 10.31 s |
| Early start | 9.442, 9.629, 9.323, 9.310 | 9.38 s |

With the early start, the median interval between the name and the
remaining inputs was 1.79 s. Another 6.27 s elapsed before the checker
started, then 1.19 s through publication. The observed 0.93 s median
difference is specific to this sample. Host load varied and a compiler
check was finishing during the first pair. A release desktop can have
less rendering time available for overlap.

### Checking a complete release export

The prover now transfers its preprocessed program to Jolt for a single
run. A second, independent helper prepares its own copy of the public
report program during proving. It gets no ledger. The parent checks program
approval and the claimed output before sending the five verification
fields. The waiting checker rejects a different name or a single changed
byte of the program. Opening a received report still uses the approved
program carried by that report.

The [native build](../reference/rust-packaging.md#the-proof-program)
also speeds up two CPU operations. The report ELF has 2,142,976 initialized
bytes. Building a tree entry per byte and then looking them up again cost
more than decoding the instructions. The loader now reads a fully backed
code range directly from a disjoint section and keeps the original lookup
for ambiguous ranges. An offline parity check compares every instruction,
initialized byte, entry point and program end with the pinned decoder for
both guests. The bytecode check evaluates independent groups of 8,192
rows with Jolt's own routine and collects them in order.

With the seven-transaction German test book, the release CLI made a
nine-page PDF in 344 ms without a proof in one run. Proving the same
report ran 3,027,957 guest instructions, padded to 4,194,304 cycles.
Before the native changes, a profile on a Threadripper 3960X recorded
548 ms loading the program in the prover, 692 ms tracing, 443 ms preparing
one bytecode check, 815 ms for the masked opening and 653 ms for the
zero-knowledge tail. The independent check took 815 ms, including another
532 ms loading the program. Individual intervals can overlap.

The following release builds targeted ordinary Linux x86-64. Each sample
includes a fresh process, rendering, proving, the independent self-check
and publication. A separate recipient using unmodified Jolt checked each
saved PDF outside the timer. Both builds already started the prover
during rendering. The samples ran in two groups of old, new, new, old.

| CPU build | Four wall times in seconds | Median |
| --- | --- | ---: |
| Sequential checker startup and upstream Jolt | 13.553, 8.337, 8.525, 8.576 | 8.55 s |
| Overlapped checker and native host changes | 7.685, 7.008, 7.116, 7.185 | 7.15 s |

This saved 1.40 s at the median in that run. Host load varied considerably.
The result does not establish a minimum wait or a speedup on other systems.
The local v2 manifest matched the pinned guests but had no release signature.
A repeat with the final packaged loader gave medians of 12.17 s and
9.08 s on a busy machine. Individual waits ranged from 6.80 to 13.99 s.
The [paired test](../../crates/kassiber-proof/gpu-bench/pdf.sh) reopened
all eight files, compared the full claims and rejected every edited copy.

### Can the proof run while the user reviews the report?

Selecting **Include Kassiber Proof** in the [desktop report dialog](../../crates/kassiber-desktop/src/reports/report/preparation.rs)
starts a local proof while the user reviews the report. The choice applies
only to the displayed export, including any permission to show names once.
Source-of-funds exports can ask a wallet server for evidence, so those still
wait for an explicit export. The CLI and assistant keep their original flow.

The [daemon](../../crates/daemon/src/proof_preview.rs) keeps the rendered bytes
and proof in memory. Rendering again can change a timestamp and invalidate
the binding to the file. The worker releases the book transaction while
proving. Save claims one preparation by its request ID and options, even
if it is still running. Before publishing, the [worker](../../crates/kassiber/src/real_store/proof.rs)
rechecks readiness, the profile, journal revision, private calculation inputs
and results under the write lock. No earlier report is required.

The [background tests](../../crates/kassiber/tests/black_box/verify_qr.rs)
use the actual desktop requests and a separate recipient check. These
samples used seven synthetic transactions on a shared Linux host, a debug
daemon and a release helper with an unsigned development manifest. The
Save column includes the book recheck and publication after the ready reply.

| Export | Preparation and check | Save once ready |
| --- | ---: | ---: |
| Full German PDF, first run | 22.59 s | 451 ms |
| Full German PDF, second run | 12.57 s | 218 ms |
| Full German XLSX | 8.26 s | 113 ms |
| Full German CSV archive | 9.80 s | 160 ms |
| Austrian E 1kv PDF for 2024 | 10.69 s | 316 ms |

These are individual measurements. An immediate Save still waits for the
computation. Dismissal, lock, changed disclosure and journal replacement
with identical totals all left no file. In separate desktop runs the
recipient verified two saved PDFs and rejected both edited copies.

Akita's internal recursive folds do not give Kassiber a reusable receipt
for part of the ledger. A recursive report would need a new guest to check
the smaller proofs, their shared inputs, ordering, completeness and
cross-boundary accounting, then bind the result to the file. The extra
proving work would have to cost less than the calculation it replaces.
This looks worth measuring for large reports sharing unchanged work.
It has no demonstrated latency benefit for this small, one-off export.
Every report remains independently verifiable without any other year.

The pinned [Jolt recursion example](https://github.com/a16z/jolt/tree/5464aee6244a9ce642bffe7a4aa4968a2c9587fb/examples/akita-recursion)
traces verification of two ordinary `JoltProof` values. It produces no
outer proof and does not check the masked `AkitaZkJoltProof` used here.
The [Akita profiling example](https://github.com/LayerZero-Labs/akita/tree/5330550721f9573e045bc18b396d1946dbe3f311/profile/akita-recursion)
checks a polynomial commitment opening and documents a Dory setup download
for proving the outer execution. Neither supplies a complete recursive
report with our privacy and setup requirements. Revisit when a guest can
verify the masked statement and an independent offline recipient can
verify the resulting outer proof without a trusted setup.

### Opening the finished PDF

The recipient can give Jolt the decoded program tables directly. Only the
prover needs the original, unpadded instructions for the emulator. On the
same synthetic nine-page report, Linux process samples every 12 ms showed
peak resident memory of 260–261 MiB when copying the tables, 179 MiB
when passing them directly and 178 MiB after the loader changes below.
These measurements cover the native recipient alone. Tests compare all
expanded rows and the full preprocessing result for both guests.

The [WebAssembly comparison](../../crates/kassiber-proof/gpu-bench/browser.mjs)
also compared the complete returned JSON and required an edited copy to
fail. Each row includes the changes above it.

| Browser build | Linear memory after one check |
| --- | ---: |
| Original loader | 371.63 MiB |
| Transfer the decoded tables | 371.44 MiB |
| Read directly from ELF sections | 336.44 MiB |
| Convert each expansion to rows immediately | 208.44 MiB |
| Reserve space from the actual section bytes | 165.56 MiB |

The largest saving came from dropping an intermediate vector that held
the entire expanded program. Jolt still expands every instruction in order
with one register allocator. All 773,239 expanded report rows matched the
original loader. The final module allocated 55% less linear memory for
this PDF in Node. Browser process memory and device limits can differ.

### Complete hybrid proof

The [standalone benchmark](../../crates/kassiber-proof/gpu-bench/README.md)
ran the eight-row ledger through the v2 report program. The program list
matched the local pin. Its signature was empty, so these runs establish
no release approval. The guest ran 1,381,656 instructions, padded to
2,097,152 cycles. Each proof used fresh randomness. A separate, unmodified
CPU helper checked it, and the complete output including the digest of
financial rows matched the native calculation. The file binding used
synthetic JSON. This measurement excludes formatting and saving a report.

The pinned Akita prover selects CPU kernels internally. The first
benchmark replaced one of them. Stage 5 projects three sets of weights over
RAM accesses, then folds them after more transcript rounds. Both passes
reuse the same 8 MiB address column and table factors on the GPU. The
benchmark fails if either pass is missing. Other work, including Akita
commitments and the opening, stays on the CPU. Execution addresses can
reveal private information, so only synthetic fixtures reach wgpu.

On Linux with a Threadripper 3960X, 24 Rayon workers for the prover and
an RTX 3090 via Vulkan, the first series had highly variable CPU wall
times (5.68–8.89 s CPU, 5.70–7.30 s hybrid). A repeat with the rebuilt
checker gave the following results. Both series alternated fresh processes
in CPU, GPU, GPU, CPU order twice. All 16 proofs passed.

| Repeat | Four wall times in seconds | Median wall | Median prove | Median check |
| --- | --- | ---: | ---: | ---: |
| CPU | 5.760, 5.880, 5.683, 5.504 | 5.72 s | 4.12 s | 0.88 s |
| CPU with two GPU passes | 5.915, 5.837, 5.968, 5.799 | 5.88 s | 4.15 s | 0.90 s |

GPU initialization took 282–300 ms and finished within the 607–632 ms
spent preparing the fixture and public program. The two GPU passes
together took 17–22 ms including extraction and transfers. In those runs
the main proving stages took 1.94–2.02 s, the opening 0.61–0.64 s and
the tail 0.43–0.51 s. These timers cover parts of proving. Wall time
also includes process and driver shutdown. The repeat shows no overall
speedup. Even with free startup, proving alone exceeds the export budget.

### Sharing the input across three proving stages

The original stage 5 optimization covered only about 16 ms of the
German PDF's CPU work. Two more expensive operations took 239 ms for
instruction inputs and 224 ms for register reads and writes in the same
profile. The current [experiment](../../crates/kassiber-proof/gpu-bench/README.md)
also runs their early rounds on the GPU. The two stages share the uploaded
instruction words, register indices and values. The first upload starts
while the CPU is making commitments. Only partial sums come back between
rounds until each table is small enough to finish on the CPU.

Measuring a real export exposed a driver cost that standalone runs with
a warm cache missed. With the helper's cleared environment, the first
combined 32-bit register shader took about eight seconds to compile on
the RTX 3090. Two specialized register pipelines now compile independently
alongside the instruction and RAM pipelines. When the adapter supports
64-bit shader arithmetic the experiment uses it. In a separate cold run
the last pipeline was ready about 1.2–1.5 s after startup, before the
prover needed it. Forced 32-bit and default runs checked intermediate
results against CPU calculations and produced complete proofs.

The PDF test uses the same [demo book](../../crates/kassiber-proof/gpu-bench/demo.csv)
for both helpers. The recipient checks the complete output and must reject
a modified PDF. An independent WebAssembly checker also accepted a GPU
export and rejected the altered file. With adapter access blocked, the
experimental helper failed the requested proof and published neither
the PDF nor its companion. Only Linux Vulkan ran on hardware.
The [offline shader check](../../crates/kassiber-proof/gpu-bench/README.md#check-the-shaders-without-a-gpu)
also caught a Vulkan workgroup layout issue the driver had accepted.
Temporary sums now use a separate storage range per workgroup. The
register index is built once per proof and reused across rounds.
All ten variants, including both commitment shaders, passed Vulkan 1.1
validation and compiled and validated
as DirectX compute shaders with DXC and DXV on Linux. Metal source
translation and Rust checks for Apple Silicon and Windows x64 cannot
establish driver behavior, memory use or speed on those machines.

An independent experiment exercised Jolt's CUDA backend on the same book.
With a 1 GiB reserve and less than 1 GiB available on the adapter it declined
the run. With a 320 MiB reserve and CPU fallback, 10 of 24 kernel requests
used CUDA. The PDF passed the independent verifier. The larger RAM and
bytecode operations exceeded the available device memory. This was a
resource-constrained test of fallback behavior. CUDA is not a dependency.

### Moving the trace commitment onto the device

The [additional experiment](../../crates/kassiber-proof/gpu-bench/README.md#isolate-the-trace-commitment)
uses Jolt's matrix and accumulates its one-hot trace columns on the GPU.
The eight-row fixture has 43 columns and 20,538,591 selected entries.
One path checks each returned coefficient against the full Jolt CPU
calculation before using the device result. Separate tests check empty
columns, committed zeros, padding and page boundaries. Both word sizes
produced proofs accepted by the independent CPU helper.

With just 257 MiB free on the RTX 3090, the original combined run ran out
of device memory. The isolated commitment passed. Requesting host-visible
storage for the large scan tables allowed all four operations to run
together. The matrix and small buffers keep their normal placement because
the shader reads them repeatedly. With the new layout the standalone proof
ran the commitment, ten instruction rounds, thirteen register rounds and
two RAM passes. Shutting down the benchmark joins pending upload and
compilation threads even on an early return.

The [paired PDF run](../../crates/kassiber-proof/gpu-bench/pdf.sh)
compared the same native CPU build with all four device operations
and host-visible scan tables. Both used the same CLI and guest. Every
fresh process included driver startup where applicable, the independent
check and publication. The machine was heavily loaded during this series.

| Nine-page German PDF | Four wall times in seconds | Median |
| --- | --- | ---: |
| CPU | 21.758, 25.987, 20.481, 22.910 | 22.334 s |
| CPU and RTX 3090 | 21.693, 20.540, 24.382, 24.045 | 22.869 s |

All eight saved files reproduced the full CPU result and all eight edited
copies failed. The difference between the medians is smaller than the
variation within each group. This demonstrates interoperability under
memory pressure and gives no evidence of an overall speedup. Compare the
two rows within this run. The earlier CPU packaging test used different
build flags and had much less contention.

The [regtest payment benchmark](../../crates/kassiber-proof/gpu-bench/README.md#check-one-through-four-payment-inputs)
also completed two fresh proofs for each of the one- through four-input
payments using the four device operations. Each answer passed the local
check. The separate CPU recipient verified the last saved answer per case
in 39–88 ms and rejected changed questions and damaged answers. The first
proof and self-check took 11.02 s, including the wait for the GPU. Later
runs took 2.99–4.77 s on that busy host with twelve prover threads.
These are interoperability results for the draft, with no speed claim.

### Using Jolt's CUDA implementation

The [isolated CUDA build](../../crates/kassiber-proof/gpu-bench/upstream/README.md)
uses Jolt's own kernels. It leaves the verifier and proof format alone.
On 28 December 2026 the pinned Jolt, [Jolt main](https://github.com/a16z/jolt/tree/74452229dc7aca119fa2346aee58b1cd64b4b321)
and the [resident planes branch](https://github.com/a16z/jolt/tree/80b7951cbc5b492d96492610888f1e4307e3d91f)
had identical Git trees for `jolt-kernels-cuda` and `jolt-cuda`. Moving to
that main revision would lose the masked Akita prover. Likewise,
[Akita main](https://github.com/LayerZero-Labs/akita/tree/08043b3aa708a620df60f35a2841efda5a5928e3)
lacked the pinned ZK crates. The [seven later commits](https://github.com/LayerZero-Labs/akita/compare/5330550721f9573e045bc18b396d1946dbe3f311...ab325213dc84d7811545c0f36545a263a601ce76)
on the Whiteout openings branch changed tests and CI only.

The [CUDA runtime](https://github.com/a16z/jolt/blob/5464aee6244a9ce642bffe7a4aa4968a2c9587fb/crates/jolt-cuda/README.md)
loads the Linux NVIDIA driver. It reports unavailable on Windows and macOS.
The pinned Metal crate provides the runtime and field arithmetic.
[Akita development](https://github.com/LayerZero-Labs/akita/tree/2039ead2f61fd5d318a7e6c1c980090585b6787f/crates/akita-metal)
adds Metal ring and commitment operations. The [Jolt Metal branch](https://github.com/a16z/jolt/tree/1fba46f8666c699a4bd6bbc8db28f7ed45a8b1ed)
has a prover feature but lacks the masked prover entry point we use.
Keep CPU support on every platform and test the combined upstream path
on Apple hardware when it is available.

Two paired series used the same nine-page German PDF, seven transactions,
Linux, an RTX 3090 and fresh helpers. Both used the same optimized CPU
code, release flags, guest programs and aggregate dispatch counters.
The first series overlapped the end of a build. The repeat started after
the build finished. Other workloads on the shared machine varied during
both series. Each series ran CPU, CUDA, CUDA, CPU twice.

| Series | Helper | Export times in seconds | Median | CUDA selections out of 24 |
| --- | --- | --- | ---: | --- |
| 1 | CPU | 11.721, 25.428, 8.058, 8.824 | 10.27 s | 0 |
| 1 | Jolt CUDA | 9.500, 7.677, 7.689, 6.614 | 7.68 s | 21, 21, 21, 21 |
| 2 | CPU | 9.152, 45.022, 20.432, 22.789 | 21.61 s | 0 |
| 2 | Jolt CUDA | 15.289, 15.592, 25.201, 28.118 | 20.40 s | 21, 18, 11, 11 |

CUDA reduced the observed median by 25% in the first series and 6% in
the second. The wide range and changing memory pressure prevent a reliable
speed estimate. These counts describe Jolt's kernel choices. A selected
implementation can share work with the CPU. The fastest complete export
still took 6.61 s. The separate CPU recipient checked all 16 reports,
matched their complete claims and rejected all 16 edited copies.
The browser checker also accepted a separate CUDA-assisted PDF and
rejected a changed byte. These development proofs used the unsigned v2
program list.

Strict mode stopped on the first decline and published nothing. A separate
initialization test on the second card reduced free memory from 342 to
41 MiB before any proof ran. Initialization failed on a card with 284 MiB
free even with a 32 MiB reserve. On a card starting with 825 MiB free,
the same smaller reserve allowed startup but the proof ran out of memory
after 11 CUDA selections. Neither failure published a file. The benchmark
keeps 192 MiB in reserve. Jolt checks this when admitting individual
operations, after startup. Repeat on a dedicated machine with
enough free memory for every supported operation before estimating the
benefit of full coverage.

### Decisions from the latency experiments

| Choice | Other options considered | Reason |
| --- | --- | --- |
| Keep each report self-contained | Reuse partial proofs through a recursive guest | Cross-part accounting and file binding add work. No dependence on another year's report. |
| Start on explicit proof selection for local reports | Start on opening the book, on preview or on Save | Overlap review with proving while keeping the choice per export. |
| Start a separate checker during proving | Prepare it later or retain a prover across exports | Overlap public work and discard private state at process exit. |
| Optimize the host loader and bytecode evaluation | Change the guest or make a permanent Jolt fork | Keep the same pinned program and public proof format. |
| Use a stable build directory per target with exclusive creation | Random temporary paths or editing the shared source cache | Reproduce the binary and prevent builds from mixing files. |
| Stream expanded rows into the verifier | Keep both full vectors or remove just one clone | Avoid holding the whole expanded program twice in WebAssembly. |
| Keep the portable CPU schedule | Cap worker counts, run independent rounds concurrently or use single-unit ThinLTO | The scheduling trials showed no reliable gain. ThinLTO roughly doubled build time for a small saving. |
| Isolate wgpu in the developer helper | Share the UI queue or install a CUDA dependency | Test several backends independently of rendering, with synthetic inputs only. |
| Share one upload between instructions and registers | Upload per stage | The same cycle data serves both scans. |
| Separate pipelines, optional 64-bit arithmetic, storage scratch | One large 32-bit pipeline and workgroup arrays | Cold compilation delayed exports. A driver accepted workgroup layouts that Vulkan validation rejected. |
| Join outstanding workers on shutdown | Detach uploads and shader compilation | A short test exposed a driver crash during process exit. |
| Use one commitment coefficient per lane and group work by matrix page | Two coefficients per lane or consecutive column order | The two-coefficient trial lost time. Reuse a matrix page across neighboring groups. |
| Make large scan tables optionally host-visible | Keep everything in device memory or put the matrix in host-visible storage too | The first layout ran out of memory. Frequent reads made the second expensive. |
| Time fresh exports and verify them again after timing | Time individual kernels or trust the export's own check alone | Count the wait through publication and test what a recipient gets. |
| Keep proofs opt-in and fail a benchmark with missing passes | Enable proofs now or silently finish on the CPU | The two-second target remains unmet. A fallback would obscure what ran on the GPU. |
| Keep the existing Whiteout versions | Move both pins to main or mix in Metal branch code | Preserve masked proofs and use the same CUDA code as upstream. |
| Add a per-call installer to the isolated Jolt build | Process-wide hook or a hard dependency on CUDA | One caller owns the device. Retries get fresh registries. The CPU entry point remains available. |
| Count CUDA selections and declines in memory | Record raw traces or accept CPU-only results | Distinguish partial use from full refusal without saving witness-dependent traces. |
| Select one GPU and reserve 192 MiB during admission | Test a 32 MiB reserve or spread work across cards | Leave room for other workloads. A smaller reserve cannot fix an initialization failure. |
| Keep one verified result in memory | Temporary files or a cache across exports | Preserve exact file bytes and discard private work on dismissal or lock. |
| Claim a running job on Save | Disable Save or start a second proof | A single click suffices even before the proof finishes. |
| Show progress in the checkbox | Add a button or a blocking progress dialog | Keep the report readable and let the user withdraw the choice. |
| Retry failed preparation on Save | Retry continuously or export without a proof | Keep the user's choice and avoid repeated private computation. |
| Keep source-of-funds proofs on explicit export | Start all proofs during review | Only local reports can run without requesting wallet data. |

### What to test before changing defaults

- **Measure larger groups of operations.** Include commitments, opening,
  transfers, synchronization and independent verification in the budget.
  Repeat the comparison with adequate free device memory and measure the
  first run in a fresh helper as well as a warm driver.
- **Keep the helper short-lived.** The [helper](../../crates/kassiber-verify/src/helper.rs)
  starts separate processes for proving and checking. Measure actual
  overlap and shutdown in release builds after an explicit export request.
  Keeping a prover alive across books would change the privacy boundary.
  Check GPU memory lifetime, driver caches, crash handling, cancellation,
  book lock and absence of network requests before using private inputs.
- **Keep the same proof on every machine.** Use the same pinned guest,
  public inputs, fresh randomness and independent offline verification.
  Test allocation failure and device loss. Before offering a GPU path,
  retry unavailable devices on the CPU when possible and check the result
  independently. A failed proof must never pass as a
  checked export. Preserve the final book-version and readiness checks.
- **Measure the default on ordinary machines.** Include integrated graphics,
  CPU-only machines, larger books and country schedules. Keep draft and
  filtered exports distinct. A default for local reports cannot authorize
  network lookups, wallet signatures or sharing a payment answer.

## Earlier work on holdings

1. **Synthetic demonstration, implemented.** Prove that distinct outputs in
   an agreed test snapshot meet the minimum and their corresponding keys
   signed this request. Keep the selection, exact sum and signatures private.
2. **Independent snapshots on regtest, [first trial complete](#live-regtest-results).**
   Specify network, block hash and
   height, eligible scripts, coinbase maturity, pending transaction exclusion,
   deterministic order and tree capacity. Build the same root from two
   independently validated nodes with separate implementations. Spend one
   selected coin, mine a block and require a new proof to exclude that coin.
   Keep the old result valid at its original snapshot. Test a competing block
   at the same height. Measure local storage and time to extract private paths.
3. **Wallet trial.** Test readable message approval on external wallets,
   including repeated keys, cancellation and unsupported scripts. Measure
   prompts and memory costs. Check that offline and no-egress modes work
   throughout. Never ask for a spending key or a payment signature.
4. **Interoperability and review.** Reproduce the guest and public tables,
   verify across independent tools, measure observable differences between
   selections and review the cryptography, snapshot rules and consent flow.
   Require a separate production profile before any mainnet use.

Even with validated snapshots, several people can cooperate to sign. A
proof cannot establish identity, exclusive ownership, absence of debt or
future spendability. No funds are reserved. Offline verification alone cannot
detect later spends or a later reorganization.

Further questions should earn their place by reducing what someone needs
to collect. Examples include meeting a threshold at an agreed exchange rate
or proving a fact from an authenticated exchange statement. Each needs its
own evidence rules. A sender-supplied price or CSV alone leaves its origin
unverified.

## Utreexo feasibility study

An isolated experiment combined [Rustreexo](https://github.com/mit-dci/rustreexo/tree/b73cbac1f425f0e849faa279982ef4f5ec9f3754)
with the draft's Jolt signature and threshold checks. Draft 0 still uses
its original synthetic tree. A Utreexo profile would need a separate version.

- A Rust reader replayed [utreexod's regtest fixtures](https://github.com/utreexo/utreexod/blob/a42c1c6440c2d13b74ef52a7624e11ff918d30e1/integration/getutreexoroots_test.go#L143-L170)
  and matched every reference root and leaf count at heights 100 and 150.
  These blocks contained only coinbase transactions.
- In a separate synthetic spend test, the sender updated a surviving
  output's path locally from public update data. It matched a fresh path
  from the full forest. The guest rejected both the spent output and the
  survivor's stale path. The earlier proof remained valid for its own block.
- Six proofs verified offline, including one through four non-coinbase
  P2WPKH outputs with 32 siblings each in a simulated forest. All fit the
  same 2^21 padded steps. A separate process checked three answers with
  public inputs alone. These tests did not validate a live chain.

**Recommendation.** Keep state updates outside Jolt. Both parties must
independently agree on the network, block height and hash, accumulator rules,
total leaves ever added and ordered roots. Bind these to the challenge.
Inside Jolt, check each private [output record](https://github.com/utreexo/utreexod/blob/a42c1c6440c2d13b74ef52a7624e11ff918d30e1/bip182/leafdata.go#L180-L208),
path, controlling signature, uniqueness and sum. Updating public Bitcoin
state creates no dependency between answers.

Two issues remain. A current Core UTXO dump loses the insertion and deletion
history needed to reproduce the same forest. Derive it by replaying validated
blocks or explicitly trust a checkpoint. [utreexod defaults to a checkpoint](https://github.com/utreexo/utreexod/blob/a42c1c6440c2d13b74ef52a7624e11ff918d30e1/README.md#L56-L64).
Also, [asking for a tip proof](https://github.com/utreexo/utreexod/blob/a42c1c6440c2d13b74ef52a7624e11ff918d30e1/rpcserver.go#L3220-L3258)
reveals the exact outpoints to the node. Use a user-controlled local index,
or reconstruct paths from public block data and updates starting before
the outputs were created. Measure this cost for an existing wallet.

## Live regtest results

The question was whether two selected outputs together reached 1 BTC at
a specific block. The test wallet received 0.6 and 0.5 test BTC. The
experiment then spent the first output on only one of two competing blocks.

| Block | Confirmed state of the selected outputs | Proof of at least 1 BTC |
| --- | --- | --- |
| 102 | Both unspent | Verified |
| 103 on branch A | Only 0.5 BTC left | Refused |
| 103 on branch B | Both unspent | Verified |
| 104 on branch B, after it won | Both unspent, payment pending again on one node | Verified |
| 105 on branch B | Payment confirmed again, only 0.5 BTC left | Refused |

**Use the wording “unspent at this block”.** At block 104, Bitcoin Core
returned the disconnected payment to its mempool. A node including pending
transactions in its answer already excluded that output. The confirmed
snapshot still included it. An offline proof cannot tell the recipient
whether a payment is pending, whether the block is still on the best chain
or whether funds will be available later. A recipient who needs a recent
answer must choose and validate the block independently.

Two Bitcoin Core 30.2 nodes and two indexed utreexod nodes
(`a42c1c6440c2d13b74ef52a7624e11ff918d30e1`) ran on an isolated regtest
network. The harness relayed mined blocks directly. The nodes switched
branches when the competing chain accumulated more work. Independent
Rustreexo replay matched the ordered roots and leaf counts at all five
states. The first run also compared individual paths with the local index.

In a second run, the sender started with the roots and leaf count at block
101, independently checked against full replay. From then on the sender
used whole blocks and [public updates by block hash](https://github.com/utreexo/utreexod/blob/a42c1c6440c2d13b74ef52a7624e11ff918d30e1/rpcserver.go#L3328-L3440).
The sender restored a local copy of the state at the fork point and applied
the winning branch. The private evidence matched full replay byte for byte
at every step. The Utreexo nodes received no requests identifying the
selected outputs. The test harness separately queried its own Bitcoin Core
node to check the results.

The experimental Jolt guest verified wallet message signatures and rejected
stale paths even with fresh signatures. A separate offline process checked
the three successful answers against their original requests. It rejected
all twelve pairings with other requests, including a different block at
the same height. No earlier answer was needed.

This was a disposable experiment with non-coinbase single-key SegWit
outputs. The test wallet had both legacy and native SegWit descriptors for
each key so Core could sign a message and spend the test output. Ordinary
wallet support remains unverified. The small test chain leaves open the
cost of reconstructing old paths, the privacy of requested block ranges,
and recovery when updates or local checkpoints are missing.

## Proving without running a node

**Research result.** A sender who already knows their outputs and the
blocks that created them can recover the private paths from one common
file. Every sender downloads the same file for the agreed block, or imports
it offline. The provider receives no coin identifiers. The recipient needs
the original question, the answer, a trusted snapshot fingerprint and an
offline verifier. Only the sender scans the large file.

An isolated prototype replayed the five regtest states above with the
nodes shut down. A publisher exported the forest in traversal order, with
one byte for the tree level and 32 bytes for each surviving leaf hash.
An empty root takes one marker byte. The sender streamed through the file,
recomputed every root and kept the paths matching locally derived hashes.
Those paths yielded the same private inputs as full replay, including when
a spend moved a surviving output up the tree. A second test began with
one scan at height 102, then used public updates and a local copy of the
state at the split. It reproduced every later result. The offline checker
accepted the three valid answers and rejected all twelve mismatched pairs.

### Cost and privacy

- At [162,652,801 unspent outputs on 9 December 2026](https://api.blockchain.info/charts/utxo-count?timespan=30days&format=json),
  33 bytes each gives approximately **5.37 GB**. This aggregate is a size
  estimate. The exact Utreexo set can differ. A single local benchmark
  streamed that many generated records in 45.4 seconds with 2,632 KiB peak
  process memory. This measured the scanner alone, excluding download,
  wallet sync and proving. The mainnet measurements below use real outputs.
- [Bitcoin chain size](https://api.blockchain.info/charts/blocks-size?timespan=1year&format=json)
  grew by 7,043 MB from 8 November to 8 December 2026. A client fetching
  whole blocks plus Utreexo updates would also need the updates. For
  occasional proofs, compare a fresh snapshot with catching up from the
  last local copy. No background sync is needed.
- A common file hides the selected coins from the download service. An
  online service can still observe IP address, timing and snapshot choice.
  Avoid wallet-specific ranges and retries. A separate wallet backend may
  already see addresses. This experiment assumed local transaction records
  and access to a compatible external signer.

### Who vouches for the snapshot?

Bitcoin headers do not authenticate the forest. The recipient can compute
it independently or choose publishers they trust. The experiment simulated
two signatures from three locally pinned test keys over the same regtest
state. Both sides rejected duplicate or missing signatures, changed state
and a different block. These keys simulated a policy. They provide no
evidence of independent operators. Enough dishonest publishers could sign
a false state, and an old, correctly signed state can become stale. Require
both parties to check the agreed block and their own trust policy locally.
Keep the provider distributing the file separate from the decision to trust
the state. No Kassiber key or service needs a privileged role.

### Smaller downloads

A local two-server private information retrieval simulation recovered the
same paths. Each server received one randomized part of a request. Combining
both requests revealed the selected bucket. A simple example with four
padded lookups would transfer about 3.23 MB in total but require roughly
286 GB of indexed records per server and about 143 GB read per lookup per
server. These are projections for a fixed layout, without evidence of
production throughput or bucket capacity. The simulation used a small test
table and no live service.

## Mainnet snapshot experiments

### Historical Utreexo replay

Bitcoin Core 30.2 validated [mainnet blocks through 14,131](https://github.com/utreexo/utreexod/blob/a42c1c6440c2d13b74ef52a7624e11ff918d30e1/blockchain/testdata/blk_0_to_14131.dat)
offline and reported 13,416 unspent outputs. Rustreexo and the Go Utreexo
implementation independently reproduced the same ten roots and 14,262
additions. There were 846 spends of earlier outputs and 19 outputs created
and spent within a block. The latter never entered the forest.

The 442,728-byte file yielded three paths identical to full-forest proofs,
including one leaf moved up by a spend. The scanner omitted a spent sample
and rejected a wrong root, a changed leaf and a truncated file. This
historical sample predates SegWit. It tests membership only.

### A fresh tree at block 965,000

A streaming reader decoded all 165,734,792 outputs in a [public Core
snapshot](https://utxo.download/) and reproduced Bitcoin Core's
[published checkpoint](https://github.com/bitcoin/bitcoin/blob/f53ba7ee780a5d49b8bdaf0339c8a8c40fd2f55b/src/kernel/chainparams.cpp#L215-L220).
The reader checked the block hash and recomputed the
[checksum of the decoded coins](https://github.com/bitcoin/bitcoin/blob/f53ba7ee780a5d49b8bdaf0339c8a8c40fd2f55b/src/kernel/coinstats.cpp#L46-L98).
This relies on the Core checkpoint. The experiment did not validate all
965,000 blocks from genesis.

The reader also built a **separate static tree** in transaction ID and
output index order. Checking the 9.47 GB input and writing the 5,469,248,136-byte
file took 183.84 seconds with 4,048 KiB peak process memory. Of the outputs,
49,600,890 were non-coinbase P2WPKH, the script type in the earlier guest.
This count says nothing about wallet support or who controls the keys.

A separate process scanned that file in **56.65 seconds** with 2,384 KiB
peak process memory. It reproduced the roots, verified three sample paths
and omitted an absent sample. Both timings are single runs on a Ryzen
Threadripper 3960X. They exclude download, node sync, Core snapshot export,
wallet work and Jolt proving. The OS may have cached the file.

The Core checksum authenticates the input relative to the pinned source.
It does **not** authenticate the derived roots to someone who receives
only the smaller file. A recipient must reproduce the tree from a checked
input or trust independent publishers who do so. Bind the exact tree
format, network, block, count and roots to the request. An old checkpoint
only answers a question about that block.

The static tree has different leaves and positions from Utreexo V1.
It requires its own versioned Jolt program and a new scan for each fresh
snapshot. The [utreexod checkpoint at 943,013](https://github.com/utreexo/utreexod/blob/a42c1c6440c2d13b74ef52a7624e11ff918d30e1/utreexoparams/params.go#L21-L26)
supplies roots without the tree needed for paths. Building a recent
history-preserving Utreexo forest and measuring incremental updates remain
open. Neither mainnet experiment produced a Jolt proof of funds.

### Operating an independent publisher

Planning estimates as of 26 December 2026 use decimal GB and TB.

- A publisher with a synced node can use its own validated state. For
  the static experiment, budget about 15 GB of temporary space for input
  and output together, plus the node, retained copies and working space.
  At one build per day the measured conversion would occupy about 92
  minutes per 30 days. Export time and load on the node are unmeasured.
- As one standalone budget example, [Hetzner AX102](https://www.hetzner.com/dedicated-rootserver/ax102/)
  lists €259 per month plus €129 setup before VAT, with 128 GB RAM, two
  1.92 TB drives and a [1 Gbit/s unmetered port](https://docs.hetzner.com/robot/general/traffic/).
  This is a price example. Minimum hardware, index size, operator time,
  monitoring, backups and uptime costs need separate measurement.
- At 50 Mbit/s one sender needs at least 14.6 minutes per copy. At 10,000
  complete downloads per month the distributor sends 54.69 TB. A dedicated
  1 Gbit/s line could serve at most about 59,240 copies in 30 days at
  continuous full utilization. Plan for bursts and protocol overhead.
- A mirror can serve identical files from several independent publishers
  that agree on their contents. At a constant 30 copies, 164.08 GB rounds
  to 165 GB-month. With the full 10 GB allowance, [R2 Standard](https://developers.cloudflare.com/r2/pricing/)
  storage alone is about $2.33 per month at $0.015/GB-month or $2.87 at
  $0.0185 for new subscriptions from 1 January 2027. Direct egress is free
  at those rates. Budget separately for requests beyond the free allocation,
  any other services, and retention peaks. The mirror has no signing role.

**Recommendation.** Keep import optional and verification offline. Test
whether independent node operators can derive identical roots for a recent
block before adding a new Jolt profile. Preserve a clear distinction between
the evidence source and the download host. Private retrieval remains
experimental. These trials are outside draft 0 and the shipping application.

## Can wallet sync collect the evidence?

**Yes, with a proof-capable local source.** Keep the wallet's existing
[output inventory](../reference/chain-observers.md#utxo-lifecycle) for
selecting coins. Ordinary Bitcoin Core, Electrum and Esplora balance
responses describe the backend's view. They carry no independently
verifiable proof that an output remains unspent. Kassiber's Electrum
transaction Merkle checks establish inclusion in a block. In a regtest
trial Core accepted the same 151-byte transaction inclusion proof both
before and after a confirmed spend.

Two local experiments used the same public test keys, captured requests,
signatures and blocks as the earlier Jolt trial. No Kassiber server or
snapshot download participated. A local bridge supplied test blocks and
Utreexo updates. Both paths still require a source for the accumulator.

- **Existing coins.** Core's watch-only wallet supplied the candidates.
  An [indexed Utreexo node](https://github.com/utreexo/utreexod/blob/a42c1c6440c2d13b74ef52a7624e11ff918d30e1/rpcserver.go#L3220-L3326)
  supplied paths for the selected outputs at its tip. The two test paths
  came in replies totalling 334 binary bytes before JSON and transport.
  The index learns exactly which outputs are queried. Keep it under the
  user's control. Building that index requires historical processing.
- **Coins watched before receipt.** A compact Utreexo node with a
  [watch-only wallet](https://github.com/utreexo/utreexod/blob/a42c1c6440c2d13b74ef52a7624e11ff918d30e1/wallet/watchonly.go#L1141-L1176)
  maintained a combined proof as blocks arrived. Its local
  [wallet RPC](https://github.com/utreexo/utreexod/blob/a42c1c6440c2d13b74ef52a7624e11ff918d30e1/rpcserver.go#L3562-L3604)
  needed no list of selected coins. Rust extracted the individual paths
  from a 168-byte proof for two outputs and a 143-byte proof for the
  survivor. A second wallet registered just after receipt found neither
  original output through three more blocks. Registration alone does
  not backfill history. A missing path means evidence unavailable.

These are tiny regtest examples. The sizes exclude node sync and the Jolt
answer. The direct path matched full replay in all five states. The compact
wallet matched it at all four tested points on one branch using independently
checked outpoints. The pinned utreexod Electrum server reported output 1
for both outputs of the same transaction. Its [listunspent handler](https://github.com/utreexo/utreexod/blob/a42c1c6440c2d13b74ef52a7624e11ff918d30e1/electrum/server.go#L423-L434)
uses the [transaction's block position](https://github.com/utreexo/utreexod/blob/a42c1c6440c2d13b74ef52a7624e11ff918d30e1/wallet/watchonly.go#L1008-L1016).
The incorrect output failed membership. Use the original transaction and
check the exact output number, amount and script. Refuse disagreements.
The experimental adapter used a known test transaction as a separate
reference. This server is unsuitable as the sole inventory source in
that revision.

Jolt verified three affirmative answers offline and refused insufficient
balances and stale paths after both confirmed spends. The recipient
must independently establish the fingerprint for the agreed network,
height and block hash before accepting the answer. A sender-supplied root
alone is insufficient. A pending spend can remove an output from Core's
wallet list while it remains provable at the last confirmed block. Describe
the claim as of that block. It cannot guarantee immediate spendability.

**Scope of the local-node experiment.** A user who already runs a proof
source could explicitly opt in. Keep private paths separate from wallet
balances. Refresh them after a change of tip, discard stale branches and
never send addresses or output selections to another provider automatically.
Leave normal sync alone when proof support is off. These trials exercised
the node protocols in isolation. They add no product support or network
permission.

## Using public Bitcoin data without an extra node

The sender's wallet selects candidates privately. The recipient needs a
way to check the same public set of eligible coins without learning the
selection. Both sides can prepare that set locally from identical public
data, save its fingerprint and check answers offline. Every answer stands
alone. No participant has to publish a file or run a service.

1. Agree on a network, block height and hash, evidence rules and minimum.
   Each side needs an independent reason to accept the block as canonical.
   For historical tests we pinned a Bitcoin Core checkpoint. Checking the
   links and transaction roots authenticates the data relative to that
   block. It does not independently validate consensus or establish the
   latest tip.
2. Start from a verified public Bitcoin Core UTXO snapshot for older
   holdings. Check its decoded coin checksum and block against an
   independently trusted reference. The experimental record format also
   uses creation block hashes, available from a common header chain.
   Apply all subsequent blocks through the agreed block. Remove spent
   outputs, including same-block spends. Keep positive, non-coinbase
   native P2WPKH outputs for this experiment.
3. Sort by the serialized outpoint and build a fresh tree locally. The
   lab reuses the earlier leaf and path calculation. It needs no Utreexo
   node, historical forest, proof index or special server API. Its roots
   are specific to this ordering and eligibility rule. Both parties check
   the rules and fingerprint before accessing any wallet. The recipient
   can then keep just the public reference and question for offline
   verification. The sender needs the private paths as well.
4. An external wallet approves a challenge for the exact question.
   Jolt checks signatures, paths, distinct outputs and the sum privately.
   Use a separate production profile binding the rules, coverage, network,
   block, root, minimum and fresh challenge. No mainnet profile ships.

**Why ordinary sync alone falls short.** A local inventory can be stale
or edited. [BIP 322](https://github.com/bitcoin/bips/blob/master/bip-0322.mediawiki#full-proof-of-funds)
still requires the verifier to establish whether coins remain unspent.
[BIP 158 filters](https://github.com/bitcoin/bips/blob/master/bip-0158.mediawiki)
can help a wallet find relevant blocks. [BIP 157](https://github.com/bitcoin/bips/blob/master/bip-0157.mediawiki#rationale)
explains why Bitcoin's block headers do not authenticate those filters.
Fetching only matching blocks can also reveal information about the wallet.

### Tests and limits

- **Real blocks.** Two independent readers used the same 12 public
  [raw blocks](https://github.com/Blockstream/esplora/blob/master/API.md#get-blockhashraw)
  from 964,989 through [965,000](https://github.com/bitcoin/bitcoin/blob/f53ba7ee780a5d49b8bdaf0339c8a8c40fd2f55b/src/kernel/chainparams.cpp#L215-L220).
  They derived identical fingerprints from 17,660,292 bytes without
  sending an address, outpoint or script. Of 61,031 eligible outputs
  created, 45,997 were spent in the interval and 15,034 remained.
  The Rust reader verified three sample paths and rejected altered,
  reordered, missing and incorrectly anchored blocks.
- **Privacy limit.** Starting with an empty set excludes all older
  payments. A successful answer would reveal that the selected coins
  came from that interval. Here the block timestamps were less than
  46 minutes apart. Only 444 outputs individually met 1 BTC, though
  combinations were possible. Avoid wallet-specific ranges and do not
  use short intervals as the default. The download host can still see
  IP address, timing and requested blocks. Allow offline import.
- **Older coins.** On regtest, the verified Core snapshot at 102 plus
  subsequent blocks reproduced all eligible records and all roots in
  fresh Core snapshots at 103, 104 and 105. The reader refused a changed
  dump and a different base block. Starting at 103 without the snapshot
  missed both earlier test payments. The two competing branches gave
  different results for the same payment.
- **Cost.** The 9.47 GB mainnet Core snapshot tested above covers
  1 September 2026. [Chain size](https://api.blockchain.info/charts/blocks-size?timespan=1year&format=json)
  grew by about 23.2 GB from 1 September through 8 December. Roughly
  33 GB per uncached participant illustrates the cost of catching up
  from that snapshot. This is an estimate, excluding headers, indexes,
  protocol overhead and retries. The previous 5.47 GB file was generated
  locally in a different experiment. It is not a prerequisite or a
  download provided by Kassiber.
- **Jolt.** A separate synthetic test with 15,034 entries used two
  public test keys for a 1 BTC question. The 106,758-byte answer verified
  offline. Insufficient funds after a spend, stale paths and changed
  requests failed. No real wallet signed and no mainnet funds were proved.

**Decision.** This is technically viable for occasional, prepared proofs.
Ordinary wallet sync cannot currently provide an instant private proof
of arbitrary current holdings under these constraints. The main open
engineering question is how cheaply two independent readers can maintain
and reproduce a recent, full-coverage fingerprint. Keep data preparation
explicit and separate from opening an incoming request. Never fall back
to revealing the selected coins.

## Reducing the download

The September–December example above includes two separate costs. The
initial Core snapshot covers older coins. Later blocks remove spent
outputs and add new ones. Cache verified state locally so a later request
can start from the last agreed block on the same chain. An answer never
depends on a prior answer.

### Smaller blocks from existing peers

[Bitcoin Core](https://github.com/bitcoin/bitcoin/blob/f53ba7ee780a5d49b8bdaf0339c8a8c40fd2f55b/src/net_processing.cpp#L2677-L2682)
responds to a standard `MSG_BLOCK` request with transactions serialized
without SegWit witness data. The inputs, outputs and transaction IDs
needed for the public set remain intact. Check block links, transaction
Merkle roots and the independently agreed end block. This cannot perform
full consensus validation, including witness verification. Both parties
still need to establish the canonical block independently.

- Bitcoin Core 30.2 served both formats over loopback on regtest. Applying
  the smaller blocks to the checked snapshot at 102 matched fresh Core
  snapshots at 103, 104 and 105.
- Locally removing witnesses from the 12 archived mainnet blocks reduced
  17,660,292 bytes to 8,850,227. The reader reproduced the full reader's
  fingerprint, and rejected changed, missing, reordered and wrongly
  anchored blocks. An additional Zstandard pass reduced the sample to
  4,042,960 bytes. This last step saves transfer only if a source supplies
  compressed files. Ordinary Bitcoin peers do not provide that encoding.
- Using [historical size and weight averages](https://mempool.space/api/v1/mining/blocks/sizes-weights/1y)
  and the [block weight definition](https://github.com/bitcoin/bips/blob/master/bip-0141.mediawiki#block-size),
  estimated later blocks fall from 23.15 to 10.87 GB. With the same
  9.47 GB snapshot that is **20.34 GB per uncached participant** instead
  of 32.62 GB. The estimate uses 293 time buckets through 8 December,
  excludes headers and protocol overhead, and averages about 111 MB
  of new data per day. Actual usage varies. Pruned peers and historical
  serving limits can prevent downloads.

No P2P client or provider fallback was added to Kassiber. Any future
retrieval needs explicit consent for that source, a byte budget and an
offline import option. A peer can see the IP address, timing and requested
block range. Keep ranges common across wallets. Cache public data only,
bind it to the network, rules and block hash, and handle reorganizations
before reusing it.

### Compact files for pre-agreed checkpoints

If **both parties independently recognize the exact derived fingerprint**,
the sender can import a common file containing just the ordered 32-byte
hashes of eligible live outputs. The wallet supplies its own candidate
records locally. The recipient needs the original question, trusted
reference, proof and verifier. Neither party should accept an arbitrary
fingerprint from the other or from the file's distributor.

The 12-block example took 481,088 bytes and recovered the same three
sample paths. A public update can copy unchanged runs, drop spent entries
and insert new hashes. Applying three different updates reproduced the
fresh file. Each new fingerprint must be authenticated separately.
An independent synthetic Jolt test verified a 106,779-byte answer and
refused stale paths after a deletion.

For block 965,000, the measured count of 49,600,890 non-coinbase P2WPKH
outputs gives an upper bound of **1.59 GB** for that list before metadata.
This estimate covers the trial's script type at that block only. A hash
list lacks the outpoints required to apply subsequent Bitcoin blocks
directly. A newer claim requires another checked list or an authenticated
update. Bitcoin Core's snapshot checksum does not certify the derived
fingerprint. Someone must first derive the file and make it available.
There is no assumed publisher, and no such mainnet download was established.

For independent preparation, cached public data and witness-free catch-up
remain useful when someone already has the data. The download rules this
out as a default. A compact file only helps with an already trusted checkpoint.

## Can this feel instant?

The working targets were under 100 kB of extra downloads, one second to
produce an answer and 100 ms to verify it. Count the cost of collecting
evidence even if it happens during sync. Assume both parties already have
their verifier and approved programs. A new counterparty must also obtain
those and decide which evidence sources to trust.

### What a server can establish

The [Esplora UTXO response](https://github.com/Blockstream/esplora/blob/master/API.md#get-addressaddressutxo)
describes the funding transaction. The confirmation block in that response
can be years older than the state we want to prove. Electrum's
[unspent list](https://electrumx.readthedocs.io/en/latest/protocol-methods.html#blockchain-scripthash-listunspent)
can reflect pending transactions. Kassiber also uses Core's
`gettxout` with the mempool included for a holdings query. None of these
calls supplies a transferable signed statement of confirmed unspent status
at a specified block. A second query for the tip can race a chain update.

[TLSNotary](https://tlsnotary.org/docs/protocol/notarization) can authenticate
the contents of a new TLS exchange. It requires a participating verifier
or a notary whose signature the recipient accepts later. The notary can
work without seeing the plaintext, though traffic timing and lengths remain
visible. [Proxy mode](https://tlsnotary.org/docs/protocol/proxy-mode) routes
the connection through the verifier and adds a network trust assumption.
Neither mode upgrades an old cache or establishes the accuracy of the
server's Bitcoin data.

In the project's [Beta 1 measurements](https://tlsnotary.org/blog/beta1-performance-next-steps)
for a 1 KB request and 2 KB response, native MPC took 3.43 s on simulated
fiber and 13.35 s on cable. It used 30.08 MB of protocol traffic, including
0.60 MB toward the prover. Native proxy mode took 0.83 s and 1.30 s
respectively. These are upstream measurements before any Kassiber proof.
The extra participant alone makes this a poor default here.

### Two ways to collect evidence during sync

Both experiments use synthetic, non-coinbase P2WPKH outputs and public test
keys. They simulate a capability the wallet server would have to add. No
endpoint was contacted with wallet data. A real implementation would need
a distinct version for each claim, independently pinned public keys, a
specific network and agreed block height and hash. An arbitrary server or
key nominated by the sender cannot establish a claim for a recipient.

- **Shared checkpoint.** A simulated provider signed one public forest
  state with Ed25519. The checker required an independently recognized
  fingerprint, so even a valid signature on a personalized root failed.
  The signed state took 140 bytes. Four private paths with 32 siblings
  and an eight-byte position each brought the total to 4,268 bytes.
  Both parties must obtain that common reference and the provider must
  maintain an index. A signature alone cannot establish that everyone
  received the same state.
- **Private receipts.** The server signs each eligible output it already
  returns, including its outpoint, creation information, value and script,
  bound to the same checkpoint and issuer. A second Jolt program checks
  each receipt alongside the wallet's signature on the fresh question,
  distinct outpoints and the minimum. The public reference is derived
  from the agreed issuer key and block. This avoids a public wallet-specific
  commitment and a global proof index. The issuer could still sign false
  data. The precise claim is that the chosen provider reported these
  outputs unspent at that block and their keys signed the question.

Under the fixture encoding, receipts add **36 + 64 × N bytes** for one
block reference and N signatures. Four outputs cost 292 bytes, 1,000 cost
64,036 bytes. These counts assume the other fields are already available.
They exclude framing, missing creation data and any repeated block labels.
N counts all outputs refreshed, including those never used in an answer.
Receipts must be renewed even for unchanged outputs at a new checkpoint.
Kassiber can skip unchanged scripts during sync today, so a real backend
would have to support refresh without disclosing any new grouping or
which outputs will be selected. A provider could learn that a user has
enabled receipts. A public issuer choice may also identify a small group.

Only collect evidence with explicit consent during a sync the user has
authorized. Never look up the selected coins on demand. A matching cache
needs zero network traffic at proof time. Missing evidence, an unknown
issuer, an expired checkpoint or a known reorganization must stop the
current claim locally. Offline verification can only speak about an
accepted historical block. It cannot detect later spends or a new fork.

### What can be reused

Paths and receipts can serve many independent questions about the same
block. An old answer cannot answer a fresh challenge. The sender still
needs wallet approval and a new proof. A recursive proof of earlier work
would need a way to connect the same private coins to fresh signatures
without exposing a stable identifier. This trial reused evidence only.
It did not implement recursion or measure any speedup from it.

### Results with private receipts

The guest rejected old receipts after a spend, including a stale receipt
for an output that survived. It rejected a wrong issuer, changed amount,
wrong wallet challenge, invalid signatures, a duplicate and a shortfall.
**A trusted issuer reporting the wrong state passed.** In that control the
test provider signed the earlier list for the later block. The guest had
no independent source against which to check it. Jolt's setup remains
transparent. A trusted data source is a separate assumption.

Five runs per case on a shared 24-core Threadripper 3960X, using the
earlier Jolt and Akita versions. Each run used a different test challenge.
Times are medians after loading the program and public tables. They exclude
external wallet approval, signing and sync. The last column is one check in
a fresh process including file reads and verifier initialization.

| Selected outputs | Padded steps | Prove | Verify | Fresh verifier |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 2^19 | 1.71 s | 56 ms | 166 ms |
| 2 | 2^20 | 2.17 s | 77 ms | 198 ms |
| 4 | 2^21 | 3.39 s | 119 ms | 202 ms |
| 1 | 2^21 | 3.96 s | 148 ms | — |

Load varied substantially. The four-output run ranged from 2.92 to
5.14 seconds. The one-output control with the same padding ran later
under load. These measurements cannot establish a relative speed ordering
at equal padding. The process reached about 1.5 GiB peak resident memory
across the series. Outgoing answers were 106,116–107,265 bytes, separate
from incoming sync data. Each verified offline. Rebinding a proof to a
different challenge failed.

The shared checkpoint experiment also missed the generation target in
all 20 runs. Its four-output median was 3.08 seconds, with a 53 ms warm
check and a 104 ms fresh verifier. The separate public signature check
averaged 0.125 ms over 1,000 repetitions. Machine load changed between
the two experiments, so these results cannot rank the two designs.

**Decision.** Keep receipts as a research option for parties who already
trust the same provider. Do not ship an instant balance claim. No ordinary
backend examined here supplies these receipts, and even the fastest
one-output run took 1.68 seconds before wallet interaction. A smaller
public work limit can reveal how few outputs were selected. Keep one
fixed limit across the supported range for a privacy-preserving default.
Revisit after demonstrating faster proving at that limit and measuring
a real provider's complete refresh for a large wallet. If independent
Bitcoin validation is essential, signed receipts alone cannot satisfy it.
