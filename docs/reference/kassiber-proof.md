# Kassiber Proof

A Kassiber Proof travels with an exported report. It shows the recipient that
a program approved by a signed Kassiber release computed what the report
claims, without showing the data behind it. Making and checking one happens on
the user's and the recipient's own computer. There is no server, account or
registry.

## What each proof shows

| Report | The recipient learns | It stays private |
| --- | --- | --- |
| Tax reports (PDF, XLSX, CSV ZIP) | Kassiber's tax engine calculated these totals from a complete, unblocked ledger. The totals of every year and wallet are in the proof | Every transaction, wallet and price |
| [Source of funds](source-of-funds-review.md) PDF | The deposit named on the page is the end of a path of confirmed Bitcoin transactions, how many, since which year and how much Bitcoin | Every other transaction ID, address and amount on the path |
| Ownership of coins (`owned`; the format and program exist, no export offers it yet) | Someone signed this message with the keys of confirmed coins worth this amount | The coins, addresses and public keys |

A tax proof needs a book without open reviews, like every tax export, and at
least one disposal or income entry.

Links the blockchain does not show count as **stated by the holder**, and the
page says how many there are. They come from pairings the user made or
reviewed, for example a payment through a mixer or an exchange. When a wallet
is missing from the book, the exporter looks for its transactions in the
blockchain first and only counts the link as stated if it finds none.

### What no proof can show

- Whether the data is complete. A missing wallet or an invented private trade
  is invisible to any calculation.
- Who made the report, or that an unmodified app did. Anyone can run the
  approved program on their own data. The signature approves the program.
- That coins are unspent today. Offline, nobody can know that.
- That a chosen policy fits the taxpayer.

## Checking one

- **Kassiber:** Reports → Verify, then choose the file.
- **Browser:** <https://kassiber.app/verify/>. The page works offline once it
  has loaded, and it offers a copy to keep.
- **Command line:** `kassiber-proof verify < Report.pdf` prints the claims as
  JSON. Each package carries the program beside `kassiber`.

A PDF carries its proof. For a workbook or a ZIP the proof is in the QR image
saved beside it, so choose that image first and the file second. A photo or
screenshot of a QR code has no proof in it.

The result is one of these:

| Result | Meaning |
| --- | --- |
| Proven, signed release | The mathematics hold and a signed release approves the program |
| Proven, development build | The mathematics hold. No release has signed this program yet |
| Changed | The file differs from the one the proof was made for |
| Invalid | The proof is wrong or its program unknown |
| Newer | The proof has a higher version. Update Kassiber or use the page |

Kassiber also compares proceeds, cost basis and gain in a tax report with the
proven totals (PDF, XLSX and CSV ZIP). The browser shows the proven totals and
leaves that comparison to the reader.

## Making one

Tick **Include Kassiber Proof** in the export, or pass `--proof` to `reports
export-pdf`, `export-xlsx`, `export-csv` or `export-source-funds-pdf`. An
ordinary export makes no proof.

On a 24-core desktop a tax report with 19 rows takes about 5 seconds, 95 rows
11 seconds (4 GB of memory) and 380 rows 33 seconds (14 GB). A source of funds
with ten transactions takes 5 seconds, about 9 on 8 cores. The proof adds
about 1.4 MB to a tax report, most of it the program itself, and 0.2 MB to a
source of funds. Checking takes under a second
natively and two to three in a browser.

A proof of a source of funds names the deposit's transaction ID. A case that
leaves that ID out gets no proof: the app hides the option, and the export
refuses with `proof_names_deposit`.

For a source of funds the exporter asks the Electrum servers the wallets
already sync from for transactions, headers and Merkle branches the book does
not hold. See [external requests](privacy-and-security.md#external-requests-complete-list).
Each server is asked only about the wallet that syncs with it. A path through a
wallet that has never synced gets no proof, because no other server may learn of
it. Everything else is offline.

## How it works

Three small programs ([`crates/kassiber-proof/guests`](../../crates/kassiber-proof/guests))
run inside a virtual machine whose every step is proven with zero knowledge:

- `report` runs Kassiber's own tax engine, the same crate the app uses, over
  the private ledger and returns the totals.
- `funds` recomputes the ID of every transaction on the path, checks that each
  spends an output of the one before, and that each is in a block of the
  [known list](#known-blocks) or in a later one with enough work.
- `owned` checks each coin the same way and its owner's signature over the
  message.

The proof system is [Jolt](https://github.com/a16z/jolt) with lattice
commitments, which need no trusted setup and resist quantum computers. It is
young, pinned to one revision and **not audited**. For that reason it never
links into `kassiber`: the separate program `kassiber-proof` makes and checks
proofs in its own process, and private data reaches it only over a pipe.
Without that program an export still works, and the proof option is hidden.

### Known blocks

`crates/kassiber-verify/data/mainnet-blocks.bin` holds the Merkle roots over
every 2,048 block hashes of the main network up to block 980,991. A
transaction in one of them is proven by its Merkle branch. A later block must
show at least half the work of the last listed one. Making such a block costs
as much as mining. Test networks are possible and the result names them.

### Format

A proof starts with `KASSIBER PROOF 1` and a line feed. Seven fields follow,
each after its length as four little-endian bytes:

1. the statement: kind, file code, and the year or the deposit, as JSON
2. the program, compressed. It travels along so a checker needs no download
3. the signed list of approved programs and known blocks
4. the release manifest and
5. its signature, both empty in a development build
6. the program's output
7. the proof

The hash of the statement is a public input, so no word of it can change. A
PDF carries the proof in comments before its last `startxref`, a QR image in
a private PNG chunk. Reading rejects any second encoding of the same proof.

### Version

The number in the first line of a proof is the version of Kassiber Proof. It
rises when a proof covers something new or its mathematics change, not with
every release. Users never see it. The link has no version either: the page and
the app read it from the file and take the checker that fits, so they must keep
the checker of every released version. An older checker answers that the proof
is newer than itself.

## Which release approved it

A program is named by the SHA-256 of its file. `programs-v1.txt` in
`crates/kassiber-verify/data` lists the three programs and the known blocks. A
release publishes it as `kassiber-proof-v1-<commit>.txt` in its signed
manifest ([release signing](release-signing.md)). The exporter puts manifest
and signature into the proof when they lie beside the executable or in the
update cache. The checker has the Ed25519 key built in:

    SHA256:UzYeHzOEIbanmYDAylIaGhI6dGFvhNOkszPXwUgzo9M

Before its release is signed, a build makes development proofs, and every
checker says so.

## Building

The three programs, on Linux x86-64. This is what the release does. The build
works in `/tmp/kassiber-proof` with a Rust installation of its own, because the
compiler derives names from paths. With that, different systems give the same
bytes:

```bash
crates/kassiber-proof/install-toolchain.sh > /tmp/proof-env
source /tmp/proof-env
crates/kassiber-proof/guests/build.sh /tmp/proof-programs
crates/kassiber-proof/guests/check.sh /tmp/proof-programs
```

`kassiber-proof` for one platform, with those programs inside:

```bash
scripts/build-proof.sh --target x86_64-unknown-linux-gnu \
  --programs /tmp/proof-programs --output /tmp/proof
```

Put the result beside `kassiber`. The debug build of `kassiber` also takes its
path from `KASSIBER_PROOF_BIN`. The browser module, which only checks:

```bash
crates/kassiber-proof/browser/build.sh /tmp/browser
node crates/kassiber-proof/browser/check.mjs /tmp/browser
```

Its build widens two lengths in the proof library that overflow 32 bits, and
turns on overflow checks, so a length that still does not fit fails the check.

### Changing a program

A changed tax engine or guest changes the program's hash, and the packaging
workflow then stops at its job `proof-programs`. Rebuild the programs as above
and pin them:

```bash
crates/kassiber-proof/guests/check.sh /tmp/proof-programs --write
```

The next release signs that list. Proofs already made keep their own program
and signature.

The tables in `schedules/v1` depend on the size of the programs only. If a
program outgrows its size, generate them again with `kassiber-proof tables`
and raise the version, because existing checkers do not know the new sizes.
`kassiber-proof blocks < headers` rebuilds the list of known blocks from raw
80-byte headers, checks their links and work, and prints the last block.
Compare that one with a source you trust.
