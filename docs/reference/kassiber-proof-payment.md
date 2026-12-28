# A private answer about one Bitcoin payment

**Regtest experiment only.** A merchant already knows an invoice address
and a minimum amount. The merchant asks a fresh question about a payment
in an agreed range of blocks. The customer sends back one proof. The
merchant can verify it offline without receiving the customer's wallet
export or asking a wallet server to sign a receipt.

The [guest](../../crates/kassiber-proof/guests/payment/src/lib.rs) proves
both parts of this statement together.

1. A transaction in the accepted range has one through four inputs.
   One output pays the agreed destination at least the requested amount.
2. Every distinct key controlling an output spent by those inputs signed
   this specific question.

The second check matters because anyone can copy a public transaction.
Valid signatures cannot tell who physically made the payment. Keys could
have changed hands. Several people may have signed the same question.
One participant's signature alone cannot cover the other participants'
inputs. Even complete coverage leaves each person's contribution unknown.
The proof also cannot identify the invoice if several payments qualify,
rule out a refund or prove a current balance. Use a fresh destination for
each invoice. Every input must spend a native SegWit P2WPKH output and
the invoice destination must also be P2WPKH.
It does not add payments together.

## Design choices

| Choice | Alternative considered | Reason |
| --- | --- | --- |
| Historical payment | Current balance | A later spend leaves a past payment intact. |
| Fresh wallet message | Public inclusion alone | An observer can copy transaction data. |
| Every input covered | Accept one signer from a joint payment | A participant may have contributed very little. |
| One signature per distinct script | Ask the same key to sign repeatedly | Each key signs the same question. The guest derives the required scripts from the spent outputs. |
| Up to four inputs | Expand the proof budget with the transaction | A single budget limits work and avoids publishing the input count through the chosen size. |
| One output meets a minimum | Exact amount or sum of multiple outputs | The invoice can be answered without publishing an overpayment or setting aggregation rules. |
| Fixed group of 16 blocks | Exact block, arbitrary range or a much larger checkpoint | The demo uses 1,280 header bytes and four branch levels. Sixteen is an experiment size, with no anonymity guarantee. |
| Pinned block and linked headers | Trust a block supplied with the answer | Both sides must agree on Bitcoin history before using wallet evidence. |
| Fixed work limit | Choose the smallest proof per transaction | All four examples use the same visible limit. Each distinct signer gets a separate check with Jolt's `ecdsa_verify`. |
| Reuse public setup | Prepare the program and tables for every proof | Only the program and public parameters determine this work. Each proof still uses fresh randomness and gets verified before it leaves the prover. |
| Shared worker pool | Separate pools for Jolt and Akita | Sharing workers reduced contention on the test machine. |
| 32 KiB of private input | Keep the 256 KiB allocation | The smaller memory layout reduces proving work. Large transactions can exceed the new limit. |
| Separate question and answer | Embed the question, transaction or PDF in every answer | The recipient already has the question. Keeping it separate avoids copying the invoice into the response. |
| Opt-in regtest guest | Extend the released report program | This leaves the approved program list intact while the claim and hardware wallet support are evaluated. |

## What someone learns

Both parties know the invoice script, minimum in satoshis, range of 16
blocks, block commitment and random challenge. The [request preview](../../crates/kassiber-proof/src/payment.rs)
lists those fields. The answer carries a version marker and a randomized
Jolt proof. There is no transaction ID, exact output amount, exact height,
input count, public key, signature or history field in the answer format.
Repeated signing prompts and local proving time can still give clues.

**The invoice address can identify the transaction on the public chain.**
A merchant who looks it up may learn the exact amount, change, inputs and
other transfers. A narrow block range and an unusual minimum can make this
easier. The privacy gain is avoiding a wallet export and keeping the
signatures and evidence out of the answer. Anyone with the original question
can verify a forwarded answer. A fresh challenge prevents reuse for a
different question. A recipient must still avoid accepting the same answer
twice for credit.

## Trust and data

Each party accepts a final regtest block height and hash independently.
The [host](../../crates/kassiber-proof/src/payment.rs) checks that the 16
headers link to that hash, computes the Bitcoin Merkle root over the
ordered block hashes and rejects a different question range or root.
The final height must end a group of 16 starting at a multiple of 16.
The harness pins height 111 and the hash captured from Bitcoin Core 30.2.
Header links alone do not validate consensus, prove that a chain is
canonical or detect a later reorganization.

The holder supplies the payment and its predecessors without witnesses,
the public keys and message signatures, a transaction Merkle branch and
the containing header. The host derives the block branch. The guest walks
the confirmed inputs in order. It rejects duplicate outpoints and checks
each predecessor transaction ID and exact output index. Two inputs can
spend different outputs from one predecessor. Two predecessors can pay the
same key. Supply each predecessor once, in order of first use. Supply each
distinct spent script's public key and signature once, also in order of
first use. The guest checks each script against the compressed public key
and verifies each ECDSA signature on the same question. Missing, extra or
misordered evidence fails locally. It checks the destination and amount on
the same output. It verifies inclusion in the header and membership in
the agreed block range. It never accepts a block on proof of work alone.
The recipient chooses their own program and public Jolt tables. No trusted
setup, new wallet server protocol or unspent output index is required.

All proof inputs in this example are local test data. Obtaining missing
transactions or Merkle branches from a server can reveal interests to
that server. There is no automatic retrieval, wallet access, signing,
sharing, mainnet workflow or integration with released verifiers.
Kassiber stays watch-only. The fixture used a disposable external Core
wallet to sign Bitcoin messages with the keys for the native SegWit
inputs. Support for that operation varies by wallet.

## Draft encoding

The 86-byte question uses fixed fields in this order.

| Bytes | Field |
| ---: | --- |
| 6 | ASCII `KPAY1` followed by byte 1 for this regtest profile |
| 4 | First block height, big-endian |
| 32 | Block root, raw SHA256d bytes in wire order |
| 20 | Public key hash of the invoice destination |
| 8 | Minimum satoshis, big-endian, from 1 through 2,100,000,000,000,000 |
| 16 | Fresh nonzero random challenge supplied by the recipient |

The [public questions](../../crates/kassiber-proof/tests/data/payment-request.json)
include the precise messages signed with Bitcoin Signed Message framing.
Each message ends with the lowercase hex SHA-256 of its question. The Jolt
public input is a postcard tuple of the root, destination hash, unsigned
minimum and message digest. Success returns true. All runs use 2^20
padded steps. Larger runs fail locally. The answer is ASCII `KPAZ1`,
byte 1 and one proof of at most 256 KiB. Checking requires the original
question. Never load a program or reference from an answer. The new
draft replaces the earlier single-input experiment. Its `KPAY0` questions
and `KPAZ0` proofs belong to the previous guest. Obtain a fresh signature
for this draft even for a single input.

The smaller memory layout changes the guest and its public tables. Both
parties must use matching versions. A proof made with the earlier 256 KiB
guest still needs that guest and its tables, even with the same `KPAZ1`
marker. The signed question format is unchanged.

## Reproduce the test

The [holder fixture](../../crates/kassiber-proof/tests/data/payment-regtest.json)
is published solely for this test. Both parties can reproduce the examples.
The [holder tests](../../crates/kassiber-proof/tests/payment.rs) independently
check each signature, script, outpoint and transaction branch with
rust-bitcoin. Bitcoin Core confirmed all five payments at height 107 in
the agreed range of blocks 96 through 111.

| Inputs | Predecessors | Distinct keys | Expected result |
| ---: | ---: | ---: | --- |
| 1 | 1 | 1 | Verify the single-input case |
| 2 | 1 | 2 | Require both keys for different outputs of the same transaction |
| 3 | 3 | 2 | Reuse one approval across two predecessors |
| 4 | 4 | 4 | Verify all four approvals |
| 5 | 3 | 3 | Refuse even with three valid approvals |

The five-input case checks that the program counts the transaction's
actual inputs. Each input spends 30,000,000 test satoshis. In the
two-input example the invoice minimum is 42,000,000 and the output pays
42,345,678. Neither input alone could have funded that payment.

### Performance

The following measurements used a 24-core Threadripper 3960X. Each payment
time is the median of three fresh proofs including self-verification.
Startup includes loading the guest and tables and preparing both prover
and verifier. Wallet prompts, evidence collection and generating the
public tables are outside these timings.

| Host build | Startup | 1 input | 2 inputs | 3 inputs | 4 inputs | Offline check after startup |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Portable x86-64 | 104 ms | 1.42 s | 1.48 s | 1.57 s | 1.91 s | 22–24 ms |
| Tuned for this CPU | 92 ms | 1.35 s | 1.44 s | 1.43 s | 1.68 s | 21–24 ms |

A separate rebuild reproduced the guest and public tables byte for byte.
In five fresh runs per case on the same CPU, the tuned four-input median
was 1.79 s (1.69–1.89 s). Startup took 99 ms. A separate recipient process
verified the final answer from each case in 20–22 ms after startup.

The earlier portable build took 2.47 s in a single four-input run. The
one-second goal remains open. Four signature checks alone took about
732,000 guest steps, exceeding the next smaller budget of 524,288 steps.
With the current budget, Jolt proving alone took about 1.21–1.60 s on
the tuned build. Each answer was about 106 kB.

The default worker count uses half the available logical CPUs on machines
with at least 32, and all available CPUs otherwise. A positive
`RAYON_NUM_THREADS` overrides it. To reproduce the CPU-specific build,
set `RUSTFLAGS="-C target-cpu=native"` for the host commands only. Keep the
portable build for distribution. Set `KASSIBER_BENCH_RUNS` to change the
number of proofs per case.

The 32 KiB limit includes the private evidence and its encoding. Even a
payment with fewer than four inputs may exceed the memory or step budget.

Run the fixture and format checks from the repository root with the host
dependencies cached.

```bash
cargo test --release --locked --offline --manifest-path crates/kassiber-proof/Cargo.toml \
  -p kassiber-proof --features payment-draft --test payment
```

For the full proof, use the [Linux guest toolchain](kassiber-proof.md#building)
with its exported environment saved as `/tmp/proof-env` and both sets of
dependencies cached. The table generator writes only to a new directory.
The [recipient test](../../crates/kassiber-proof/tests/payment_recipient.rs)
runs in a separate executable with only the public fixture. Rejection
tests can print guest assertion failures. Check the final test results.

```bash
set -euo pipefail
export CARGO_NET_OFFLINE=true
demo=$(mktemp -d)
export KASSIBER_PAYMENT_DEMO="$demo"
cd crates/kassiber-proof
(
  source /tmp/proof-env
  unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_TARGET_DIR
  JOLT_FUNC_NAME=payment CARGO_BUILD_BUILD_DIR="$demo/guest-build" \
    "$JOLT" build -p kassiber-proof-payment --mode no-std \
    --stack-size 32768 --heap-size 65536 -- --locked --release \
    --target-dir "$demo/guest-target" --features guest
  "$RISCV_OBJCOPY" --wildcard --strip-all --keep-symbol='$x*' --keep-symbol='$d*' \
    --remove-section=.comment \
    "$demo"/guest-target/riscv64imac-*/release/kassiber-proof-payment \
    "$demo/payment.elf"
  tables=("$CARGO_HOME"/git/checkouts/jolt-*/5464aee/crates/jolt-akita/schedules)
  test "${#tables[@]}" -eq 1
  test -d "${tables[0]}"
  printf '%s\n' "${tables[0]}" > "$demo/plain-path"
)
export JOLT_PLAIN_TABLES="$(cat "$demo/plain-path")"
tests=(cargo test --locked --release -p kassiber-proof --features payment-draft)
"${tests[@]}" --test payment -- --ignored --exact build_demo_tables
"${tests[@]}" --test payment -- --include-ignored --skip build_demo_tables --skip benchmark
"${tests[@]}" --test payment -- --ignored --exact benchmark --nocapture
"${tests[@]}" --test payment_recipient -- --ignored --nocapture
```

The unsigned demo ELF, its tables and the four sample answers remain in
`$demo`. Repeat the last two commands with that directory to generate fresh
proofs and verify them again.

The [optional GPU experiment](../../crates/kassiber-proof/gpu-bench/README.md#check-one-through-four-payment-inputs)
can use the same guest, public tables and four regtest cases. A separate
CPU recipient checks the answers. These device tests use only the public
test fixtures and add no GPU dependency to Kassiber.
