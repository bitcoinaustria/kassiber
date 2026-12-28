# Kassiber Proof — minimal disclosure, draft 0

**Experimental, synthetic Bitcoin only.** Anyone can implement this
[MIT-licensed](../../LICENSE) draft. All example keys are public and
anyone can produce the example answer. Never use them for real funds.
No released Kassiber report, verifier UI or wallet accepts these messages.
See the [design and milestones](../plan/25-minimal-disclosure.md).

## One question and one affirmative answer

> In the agreed test snapshot, do distinct outputs whose keys signed this
> request add up to at least 100,000,000 satoshis?

The [example](../../crates/kassiber-verify/tests/data/holdings-draft.json)
uses a 60,000,000 sat output and a 50,000,000 sat output. The answer
contains the original question and a randomized proof. It omits the selected
outpoints, individual amounts, sum, keys, signatures and membership paths.
The fixture is public, so inferences from the known set remain possible.

The recipient chooses a snapshot independently, generates a fresh 16-byte
challenge from a cryptographically secure random source and keeps the original
request. The sender checks the snapshot independently and reviews all public
fields before choosing to proceed. Opening a request must never trigger wallet
access, signing, network access or sharing. Failure or refusal stays local.
There is no negative response. Both sides work offline.

A verified answer establishes membership and valid signatures relative to
the selected root. The root alone cannot establish that the outputs were
unspent on Bitcoin. Block height and hash are signed labels in this draft.
Several signers may cooperate. No identity, exclusive ownership, total
wealth, absence of liabilities or continued availability follows.

## Request

Concatenate the fields in order. All offsets are zero-based. Reject any
length other than 98, unknown version or profile, or invalid field. Hashes
and challenge are raw bytes, with no reversal. Hex in examples is lowercase.

| Offset | Bytes | Value |
| ---: | ---: | --- |
| 0 | 5 | ASCII `KASK0` |
| 5 | 1 | `01` hex, synthetic BTC minimum |
| 6 | 8 | Unsigned big-endian minimum in sats, 1 through 2,100,000,000,000,000 |
| 14 | 4 | Unsigned big-endian nonzero block height |
| 18 | 32 | Block identifier, cannot be all zero |
| 50 | 32 | Snapshot Merkle root, cannot be all zero |
| 82 | 16 | Challenge, cannot be all zero |

The preview shows the profile as `synthetic_btc_at_least`, minimum, height,
block, root and challenge. The JSON preview is for display only. There are
no optional fields, wallet identifiers, addresses, callbacks or programs.

### Message and public input

Write the following ASCII text on one line with single spaces and no final
newline. Substitute unsigned decimal integers without leading zeros and the
64 lowercase hex characters of SHA-256 over all 98 request bytes.

```text
Kassiber demo 0 synthetic minimum {minimum} sats block {height} request {request_sha256}
```

Let `H` denote SHA-256 and `||` byte concatenation. Compute the Bitcoin
message digest as `H(H(0x18 || "Bitcoin Signed Message:\n" || len || text))`.
Here `\n` is one LF byte and `len` is the byte length of the substituted
text as one byte, always below 253. The test signs this digest with
secp256k1 ECDSA. The pinned guest requires a nonzero digest below the
curve order when read as an unsigned big-endian scalar. If this condition
fails, discard the request and generate a new challenge.

The public Jolt input is `root || unsigned_LEB128(minimum) || digest` using
the shortest integer encoding. The expected output is exactly eight bytes
`01 00 00 00 00 00 00 00`. The verifier reconstructs both from its own
request. The signature covers all fields through the request hash.

## Private evidence

The [guest](../../crates/kassiber-proof/guests/holdings/src/lib.rs) receives
one postcard byte string as untrusted advice, with its unsigned LEB128 length
prefix. Its contents are a one-byte count from 1 through 4 followed by that
many 1,095-byte records. No trailing bytes are allowed in the string.

| Bytes | Record field |
| ---: | --- |
| 67 | Leaf preimage as defined below |
| 4 | Unsigned little-endian tree position below 2^28 |
| 896 | 28 sibling hashes of 32 bytes each, starting at leaf level |
| 64 | Public key coordinates x then y, each 32 bytes big-endian |
| 64 | Compact ECDSA signature r then s, each 32 bytes big-endian |

The leaf preimage is `0x00 || txid || vout || sats || script`. Use the 32
transaction ID bytes in Bitcoin wire order, a little-endian u32 output index,
a little-endian u64 amount and the 22-byte native P2WPKH script. The script
is `0x00 || 0x14 || RIPEMD160(H(compressed_key))`, using SEC compressed
encoding. Check the key is a finite point on secp256k1 and the signature
verifies the message digest for that key. Require strictly increasing
lexicographic order of the 36 raw `txid || vout` bytes to exclude duplicates.

Start at `H(leaf_preimage)`. At each level form
`H(0x01 || left || right)`, placing the current node on the left if the
least significant position bit is zero and on the right otherwise.
Shift the position right once. Each path must finish at the requested root
with position zero. Every amount and their checked sum must be between
1 and 2,100,000,000,000,000 sats inclusive. Require the sum to reach or
exceed the minimum.

## Answer and verification

| Offset | Bytes | Value |
| ---: | ---: | --- |
| 0 | 5 | ASCII `KANS0` |
| 5 | 98 | Original request, byte for byte |
| 103 | 4 | Proof length N as a big-endian u32, 1 through 262,144 |
| 107 | N | Jolt proof bytes |

Reject any other length, prefix or request before decoding the proof.
Compare against the recipient's original request, including the challenge.
Never accept a question solely because it came with an answer. Verify with
the locally chosen guest and public tables. Require a complete successful
verification for the exact input and positive output. Parsing a frame alone
is insufficient. Never fall back to a file comparison or a report proof.

The [reference verifier](../../crates/kassiber-proof/src/verify.rs) uses
Jolt `5464aee6244a9ce642bffe7a4aa4968a2c9587fb` with Akita
`5330550721f9573e045bc18b396d1946dbe3f311` in zero-knowledge mode,
direct completion and opening parameters (2, 7, 256). Serialize
`AkitaZkJoltProof<AkitaField, AkitaCommitment>` with bincode 2 standard
Serde encoding. Decode with an 8 MiB limit and require full consumption.
The guest uses 4 KiB input and output buffers, 256 KiB untrusted advice,
a 64 KiB stack and a 1 MiB heap. Require an untrusted advice commitment
and exactly 2^21 padded steps. The public tables require no trusted setup.

Use the same locally built ELF on both sides for this experiment. There is
no approved binary for this profile. No code, tables, approval or source
of trust travels in the answer. A future stable profile needs reproducible
artifacts with independently pinned identifiers.

The challenge binds an answer to a request. Copies still verify for that
request. A recipient requiring freshness must accept only a currently
outstanding challenge and retire it locally on acceptance. This protocol
has no expiry field or global record. Fixed padding removes the varying step
count from the public statement. Serialized size, timing, unusual thresholds,
reused challenges and other metadata can still reveal information.

## Conformance

The [public vector](../../crates/kassiber-verify/tests/data/holdings-draft.json)
gives the preview, request, exact message, public input, output and a valid
frame containing the deliberately invalid three-byte proof `07 08 09`.
A frame reader must pass those three bytes to the verifier, which must reject
them. Proof randomness makes byte comparison unsuitable for positive tests.

To reconstruct the fixture, set height to 1000, block to
`H(ASCII("Kassiber synthetic block 1000"))`, challenge to bytes 0 through
15 in order and minimum to 100,000,000 sats. Populate positions i = 0 to 31.
Use `H(ASCII("fixture output " || decimal(i)))` directly for the txid bytes,
output index zero and the public key derived from 32 repetitions of the
byte i + 1 as the test secret. Position zero has 60,000,000 sats. All other
populated positions have 50,000,000 sats. Fill every other leaf with
`H(0x02)` and use the same parent rule for empty subtrees. Select positions
0 and 1 and sort their records by outpoint before proving.

The [format tests](../../crates/kassiber-verify/tests/disclosure.rs) run
without Jolt. From the repository root with dependencies cached, run

```bash
cargo test --locked --offline --manifest-path crates/kassiber-verify/Cargo.toml \
  --features proof --test disclosure
```

The [end-to-end tests](../../crates/kassiber-proof/tests/holdings.rs)
build the fixture, generate randomized proofs for one through four outputs
and check rejection cases. These include an altered request even when the
new threshold is lower, a damaged proof, duplicate outputs, a removed output,
bad signatures and a shortfall of one satoshi. Guest assertions in the
negative tests are expected. Check the final test result.

Use the [Linux guest toolchain](kassiber-proof.md#building) with its
environment saved as `/tmp/proof-env`. Cache both host and guest dependencies
before the offline run. From the repository root in Bash, run

```bash
set -euo pipefail
export CARGO_NET_OFFLINE=true
KASSIBER_HOLDINGS_DEMO="$(mktemp -d)"
export KASSIBER_HOLDINGS_DEMO
cd crates/kassiber-proof
demo="$KASSIBER_HOLDINGS_DEMO"
(
  source /tmp/proof-env
  unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_TARGET_DIR
  JOLT_FUNC_NAME=holdings CARGO_BUILD_BUILD_DIR="$demo/guest-build" \
    "$JOLT" build -p kassiber-proof-holdings --mode no-std \
    --stack-size 65536 --heap-size 1048576 -- --locked --release \
    --target-dir "$demo/guest-target" --features guest
  "$RISCV_OBJCOPY" --wildcard --strip-all --keep-symbol='$x*' --keep-symbol='$d*' \
    --remove-section=.comment \
    "$demo"/guest-target/riscv64imac-*/release/kassiber-proof-holdings \
    "$demo/holdings.elf"
  tables=("$CARGO_HOME"/git/checkouts/jolt-*/5464aee/crates/jolt-akita/schedules)
  test "${#tables[@]}" -eq 1
  test -d "${tables[0]}"
  printf '%s\n' "${tables[0]}" > "$demo/plain-path"
)
export JOLT_PLAIN_TABLES="$(cat "$demo/plain-path")"
tests=(cargo test --locked --release -p kassiber-proof --features holdings-draft --test holdings)
"${tests[@]}" -- --ignored --exact build_demo_tables
"${tests[@]}" -- --include-ignored --skip build_demo_tables
```

The tables test creates a fresh directory and refuses to replace one.
To repeat just the proof checks, reuse the same environment and last command.
This experiment never changes the signed program list.
