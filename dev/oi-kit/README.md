# OI Kit replacement trial

This records the original Mac experiment. The [Ripper integration](ripper.md)
describes the current branch, including the port of tool-enabled chat.
Use the [local model benchmark](local-model.md) to evaluate small models
on 30 question families across ten synthetic books.

**Recommendation.** Continue with native OI Kit for read-only analysis in a separate
process. Give it ownership of model turns, tool selection and conversation
assembly. Keep the financial API, permissions, book binding, disclosure rules
and exact arithmetic in Kassiber. Retire the duplicate scheduling adapter
after this experiment. It added complexity without improving correctness.

Tested on Apple Silicon using Kassiber `f84b37d90a4e2d1509dbcff8026d3a9486601f4d`
and [Goose OI Kit alpha.17](https://github.com/aaif-goose/goose/tree/1e8021b9d08d997240476e260dbf1ffa71e63626).
The local source bundle is separate from the shipping workspace. No
Kassiber network or process restrictions were relaxed. The experimental
binaries and dependency graph have not passed the production admission review.

## Live results

Two models on the same CLI Proxy each attempted three tasks once per variant.
The four synthetic signet wallets had 2-of-3, 2-of-2, 1-of-2 and unknown
policies. Tasks covered signing thresholds, single-person losses and all
two-person losses across the book. Each answer had to match a hand-enumerated
result for every wallet. Equal names denoted confirmed identities in this
fixture. The test measures quorum analysis, not recovery readiness.

| Path | Correct | Requests | Input tokens | Output tokens | Requests with fixture markers | Total seconds |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Stock | 5/6 | 24 | 52,251 | 1,162 | 18 | 58.2 |
| Isolated scheduler | 5/6 | 22 | 47,279 | 1,155 | 16 | 57.0 |
| Native OI Kit | 5/6 | 22 | 46,453 | 1,163 | 16 | 57.4 |
| Native OI Kit with Code Mode | 5/6 | 18 | 6,756 | 1,021 | 0 | 48.1 |

[Per-trial measurements](results.csv) include first-request hashes. The three
direct paths had byte-identical initial requests per model and task. Follow-up
messages depend on model batching and result serialization. Wall times include
the CLI, adapter, proxy and local execution. Sampling, proxy cache behavior and
run order were uncontrolled. These small totals cannot establish a speed or
reliability ranking.

- `gpt-6.2-sol` passed every task. Its three programs also worked on a second
  synthetic topology with five wallets, different IDs and different thresholds.
- `gpt-6-luna` failed the pairs task on all four paths. Its program formed pairs
  within each wallet. A 2-of-2 wallet with signers B and C also loses quorum
  when A and B disappear. The script missed such pairs on both topologies.
  The original direct failures retained the failing assertion only. Their
  specific wrong answers cannot be reconstructed.

## What changed

**Stock and isolated scheduler.** Both ran real incognito CLI chat with Full
access on disposable books. A local fixture adapter forwarded two wallet reads
to the model. The isolated build replaced round and per-call iteration with
OI Kit state-machine, tool and budget operations. Only positions and counts
cross the scheduler pipe. This keeps original IDs, duplicate refusals, raw
arguments, results, approvals, cancellation and provider history in Kassiber.
The scheduler passed 45 chat tests, 54 CLI and tool tests and 3 scheduler tests.
The stock CLI passed the same 54 CLI and tool tests.

**Native.** OI Kit ran its own inference, approval, unhandled-call and tool
operations, conversation and OpenAI message conversion. The harness relayed
HTTPS and dispatched the two calls through the real read-only MCP grant.
The CLI supplied the opening prompt and received the answer. This tests a
replacement for a slice of the assistant. Private sharing, mutation approval,
recovery, saved history and streaming UI parity remain open. The 99 Kassiber
regressions above apply to the scheduler integration only.

**Code Mode.** The same native controller exposed function discovery and a
terminal JavaScript submission. The remote conversation ended before reading
the local signing snapshot. A fresh Boa worker ran the program against opaque
wallet and signer references. The implementation uses the Goose interaction
pattern and Kassiber worker sandbox. Goose's JavaScript extension lives outside
the OI Kit agent crate. The shorter system prompt, different schemas and local
calculation together reduced provider input by 87% versus stock. The initial
Luna inventory prompt alone fell from 1,307 tokens to 294. The user question
and API descriptions still went to the proxy. The fixture scanned outbound
payloads for known identifiers, labels, signer names and key material. No
Code Mode payload matched a fixture marker. All 24 SQL dumps were unchanged.
This is a scoped test, not a proof of confidentiality. Arbitrary user prompts
can contain sensitive information. The worker has time, stack and output
limits but lacks a hard macOS memory cap. Keep it off real books.

## Integration cost

The monolithic prototype passed the 45 chat tests but failed 9 of 54 broader
tests. Enabling only `serde_json/preserve_order` on stock reproduced exactly
the same nine failures. OI Kit legitimately requests insertion ordering.
Kassiber assumes sorted maps when building custody records and searching
their columns. Some other tests also depend on serialized key order.
Fix the implicit sorted-column assumption and review canonical serialization
before reconsidering a shared build. Regenerating goldens would hide the issue.

With the same macOS test-harness dev profile and Apple strip flags, the stock
CLI measured 440,741,984 bytes and the combined binary 442,653,184 bytes.
Normal and build dependencies grew from 533 to 655 distinct package/version
pairs. The isolated CLI measured 440,780,208 bytes plus a 2,529,416-byte
scheduler. The separate native controller measured 11,088,336 bytes and its
optional Boa worker 20,579,088 bytes. These are development measurements.
Cargo's automatic symbol stripping warned about libLLVM, so all measurements
used copies stripped with the system tool.

The isolated adapter added 34 lines and removed 23 in the turn file, plus
270 lines of scheduler, pipe client and helper. That is **281 net additional
Rust lines** before tests. Native used 209 Rust lines for its controller plus
the host harness. Its smaller scope prevents claiming production deletions.

The tagged alpha's optional MLX provider did not build against its resolved
SafeMLX API. It used the old generation method and mismatched token counter
types. All live trials used CLI Proxy. No embedded inference result is claimed.

## Next decision

Try native OI Kit on a broader read-only catalog with the same book and
disclosure boundary. Prove cancellation, stale-book rejection, private
continuations and safe error handling before retiring matching host code.
For Code Mode, test the generated program on a small counterexample before
showing a consequential conclusion. Any retry must use synthetic feedback
only. A model-generated answer or program cannot establish custody or a
successful recovery.
