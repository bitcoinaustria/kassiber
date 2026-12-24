# Local export proofs

## What the recipient can check

The proof travels with an ordinary export. There is no separate report to
request. The [Rust verifier](../../crates/kassiber-verify/README.md), desktop
and offline web page work without a server. Three questions have different
answers.

1. Does this file match the code? The salted comparison covers the original
   file or a folder's relative paths and file contents. A QR scan gives
   this comparison. Anyone can replace both a code and its file.
2. What did the proof program do? A KEXPORT1 receipt proves that the program
   processed the bytes and computed the matching file code. Anyone with
   those bytes can run this program, including a modified client. A file
   proof alone offers no additional evidence of authorship or accounting
   correctness over a comparison. For full reports the sender can also
   include a KLEDGER1 calculation in the same execution.
3. Which release approved the program? An authenticated release manifest
   supplies the approving version, full commit and signing key. An unsigned
   development image is labelled separately. Multiple versions can approve
   identical code. Neither result identifies the installed application, the
   report author or the time of generation. QR build labels are self-reported.

### Checking the original

* Select the original report PDF. The verifier removes only a canonically
  encoded proof comment block, verifies the receipt, recomputes its file
  code over the remaining bytes and verifies the embedded comparison page.
  The companion QR covers the entire finished PDF, including the receipt.
* For a workbook, CSV, archive, folder or one-page transaction confirmation,
  select the original companion PNG and then the original file or folder.
  Keep the image outside the folder. The proof resides in a private PNG
  chunk. A screenshot, camera scan or re-encoded image can lose the proof.
  The web page and desktop compare the decoded QR to the receipt. Both
  also accept original PNGs without a receipt for file comparison alone.
  The command-line receipt checker uses the code inside the verified receipt.
* For a source-of-funds bundle the proof covers the archive. Its inner PDF
  has its own comparison page. Neither check authenticates attached evidence.
* Use a separately received trusted code when checking a file against an
  earlier copy. A bare match never upgrades to a program approval.

### What the calculated totals mean

The guest executes the same schema-2 `ledger_typed` calculation as the
journal pipeline, sequentially. Every public summary row includes tax year,
asset, event type, holding classification, quantity, proceeds, basis, gain
or loss and any expenses. The public journal includes engine version, policy,
method and pool scope. All amounts stay exact.

The guest receives the file bytes and private ledger as separate inputs.
It computes the file code and the ledger results independently. Someone
can prove a calculation alongside a file containing different numbers.
The website shows the proven totals for manual comparison. The desktop
and the lightweight receipt checker also stop at the receipt and file.

### Checking the numbers in the file

Run the offline `kassiber-proof` reader on the original export. It needs
neither a book nor a prover. For a full report with calculated totals,
it independently sums the proven rows and requires the following three
figures to match to two decimal places, with ties rounded to even.

* `realized_proceeds` includes income.
* `realized_cost_basis` covers disposals.
* `realized_gain` includes income and uses the separately calculated gain
  or loss. Subtracting two already rounded numbers can differ by one cent.

This check applies across countries. It uses the report summary in the
PDF, stored numeric summary cells in XLSX, or `summary.csv` in the CSV ZIP.
The archive reader checks the ZIP structure and the CSV manifest hashes.
It reconstructs the archive byte for byte using the exporter’s Windows
or Unix ZIP marker. All entries must use the same marker.
Excel styles or overlays may change what a spreadsheet application shows.
The reader reports the unit label from the document. Its currency and the
other report fields remain unverified. The exporter runs the same checks
before publishing an export with calculated totals.

For eligible PDFs the reader also reproduces the complete PDF from the
formatted print data in its `KassiberPrint1` comments, using the local
Typst template, fonts and document timestamp. It requires identical bytes
and independently checks the reserved QR slot. Use the matching renderer
version. This checks how supplied data was rendered. Rendering alone says
nothing about its correctness. Minimal-disclosure PDFs, source-of-funds
documents and one-page confirmations omit this data. Allow memory and
CPU time for rendering when checking unfamiliar documents.

Read the JSON result before relying on it. `checked.file` confirms a
match, `checked.pdf_render` records successful reproduction, and
`checked.calculated_fields` lists exactly which figures matched. An empty
list means no figures were checked. `checked.source` identifies where to
look in the document. Require a non-null `release` separately if the
recipient needs a signed program approval.

The sender chooses the private inputs and policy. A proof cannot establish
the truth or completeness of a book, currency, applicable law, correct policy
selection, freshness of prices or legal suitability. It does not validate
country form mappings, portfolio valuations, exchange statements or custody.
Readiness checks run on the host. A recipient cannot infer those checks
from the receipt.

## Build and export

The release workflow packages the local prover in the CLI and desktop app
for Linux x86-64, Apple Silicon macOS and Windows x64. Each runs the same
embedded calculation program. The browser only verifies. No compiler,
remote service or separate prover download is needed at export time.
Release attribution still needs the signed files described below.

The additional Linux x86-64 archive `kassiber-proof-linux-x64.tar.gz`
contains the same CLI and the offline reader. It requires glibc 2.35 or
later and libstdc++. Recipients can also build just the reader using the
repository's Rust toolchain.

```bash
cargo build --locked --release -p kassiber-reports --bin kassiber-proof --features proof-reader
target/release/kassiber-proof Report.pdf
target/release/kassiber-proof Report.xlsx.verify-qr.png Report.xlsx
target/release/kassiber-proof Report.zip.verify-qr.png Report.zip
target/release/kassiber-proof Export.verify-qr.png Export/
```

The two-argument form also accepts a raw export receipt (`.kproof`) in
place of the original PNG. For a report PDF use the single-argument form
to check the embedded receipt and reproduce the document.

Recipients can build a smaller standalone checker with the pinned Rust
toolchain alone. This build only offers `verify` and `record`. It omits the
CPU prover and the private input path. No RISC Zero compiler is needed.

```bash
cargo run --locked --release --no-default-features \
  --manifest-path dev/report-proof/prover/Cargo.toml -- verify Report.pdf
```

Use Rust from the repository pin and the RISC Zero Rust fork r0.1.97.0
for the guest. The release workflow pins the Linux x86-64 archive and SHA-256
in `dev/report-proof/install-toolchain.sh`.
Extract it into a fresh directory, set `RISC0_RUST` to that absolute path,
and use an absolute target directory. The host prover also needs a C++
compiler. Only the guest uses the fork's older compiler. The guest script
sets its linker and atomic lowering flags and remaps build paths. Cargo
includes absolute paths in the metadata of local dependencies outside the
guest workspace. The guest compiler wrapper gives those crates stable
name-and-version identifiers. Use a fresh target directory when changing
the wrapper. CI builds again from a separate source directory and compares
the two ELF files byte for byte before packaging.

```bash
export CARGO_TARGET_DIR="$PWD/target/ledger"
export CC=clang CXX=clang++
dev/report-proof/guest/build.sh
export KASSIBER_LEDGER_ELF="$CARGO_TARGET_DIR/riscv32im-risc0-zkvm-elf/release/kassiber-ledger-guest"
cargo build --locked --release -p kassiber --features ledger-proof
cargo build --locked --release --manifest-path dev/report-proof/prover/Cargo.toml
cargo build --locked --release --no-default-features --features ledger-proof \
  --manifest-path crates/kassiber-desktop/Cargo.toml
export KASSIBER_BIN="$CARGO_TARGET_DIR/release/kassiber"
"$KASSIBER_BIN" reports export-pdf --calculation-proof --file Report.pdf
"$KASSIBER_BIN" reports export-xlsx --export-proof --file Report.xlsx
"$KASSIBER_BIN" reports export-csv --calculation-proof --file Report.zip
checker="$CARGO_TARGET_DIR/release/kassiber-ledger-prover"
"$checker" verify Report.pdf
"$checker" verify Report.xlsx.verify-qr.png Report.xlsx
"$checker" verify Report.zip.verify-qr.png Report.zip
```

For native packaging, point `KASSIBER_LEDGER_ELF` at the checked
`kassiber-calculation.elf` before running both [release build scripts](rust-packaging.md).
This also enables proofs for one-page confirmations saved directly by the app.
Plain Cargo builds without the feature and embedded guest retain file comparison.
The Windows packaging scripts apply the compatibility change described in
[Rust packaging](rust-packaging.md) before invoking Cargo.

Report and transaction exports default to a quick QR comparison. No prover
runs during previews or ordinary saves. To include a local zero-knowledge
proof of the file, select **Add a ZK file proof** for that save or pass
`--export-proof` on the CLI. This can take minutes. For `reports cross-check`,
a proof requires `--xlsx`. The CLI's `--no-verify-qr` omits both comparison
codes and conflicts with either proof flag. Check the returned `verify_qr`
status. A failed companion can leave a completed file without its proof.

Select **Include calculated ledger totals** as well or use
`--calculation-proof` on its own to include the file proof and disclose
summary rows and settings for all years and wallets of the active book. The full PDF, XLSX and CSV ZIP support this option.
Choose a new filename. Filtered requests, drafts, blockers, stale journals,
quarantines and empty summaries are refused. For this option the host takes
a short snapshot before proving and checks the private request and input
version again before publication. The usual saved marker includes the final
artifact. Proof-bearing report PDFs use the same short transactions. A change to the
SQLite data version before publication invalidates the prepared export.

Standalone integrators can pipe a private schema-2 ledger request to
`kassiber-ledger-prover measure GUEST`, `prove GUEST` or `pdf GUEST`.
Measure returns the guest cycle count. Prove and pdf return binary stdout
and accept an optional manifest and detached signature after GUEST. Only
the pinned program can execute. A standalone calculation has no book
admission checks. The request stays in memory. Keep it out of logs and
shell history. The program uses a local CPU prover with development receipts
disabled. There is no cloud fallback. The packages use the CPU on all three
platforms. They do not enable CUDA. The pinned RISC Zero circuits use the
CPU for segment and recursion proofs even on Apple Silicon, where compiling
the library requires the Metal toolchain.

On a shared test machine a synthetic five-page full PDF with two
transactions took 219 seconds to prove. The XLSX took 177 seconds and
the CSV ZIP 174 seconds, all with calculated totals. The summary PDF
without totals took 55 seconds. Native checking including startup took
40 to 177 ms across these four files.

In a second run with other builds sharing the CPU, the same five-page
report took 0.31 seconds with the default QR comparison, 84 seconds with
`--export-proof` and 303 seconds with `--calculation-proof`. The independent
reader reproduced and checked each proof-bearing PDF in about 0.11 seconds.
These are individual measurements. Larger books can take much longer. Limits are 16 MiB for all private input
including framing, 128 Mi cycles per session, a 256 KiB journal and a 1 MiB
proof bundle. The experimental protocol needs independent review before
institutional use.

## Signing and updating the program

The release job rebuilds the guest from the tag and checks its RISC Zero
image ID against [the pin](../../crates/kassiber-verify/src/ledger-image.txt).
It stages the guest ELF and `kassiber-ledger-v1-<full commit>.txt`. The latter
contains `KLEDGER1` and the lowercase image ID, each followed by LF.
The normal [release manifest](release-signing.md) signs the artifact names,
SHA-256 hashes and release version. No report or user key enters signing.
The verifier pins the existing SSH Ed25519 key and `kassiber-release` namespace.
Old manifests with no program entry cannot authorize a calculation.

For a signed result, distribute the signed manifest and its .sig beside a
portable backend executable, named `kassiber-<version>-manifest.txt` and
`kassiber-<version>-manifest.txt.sig`. Both files travel in the proof.
Absence of both yields the explicit development status. Partial or invalid
metadata fails verification. Do not modify a sealed macOS bundle or a read-only
AppImage. Such installations can generate proofs without a signed release claim.
Verification never checks for updates. Revocation,
new key pins and new proof formats require an updated verifier.

When code, compiler, dependencies or a source location changes the image,
review the change, reproduce the build and use the standalone `record GUEST`
command to inspect its ID. Update the pin and real synthetic test receipt
together. Rebuild the website Wasm and offline copy. A matching image ID
alone must never be treated as a release signature.

## Separate future claims

Wallet control would require a fresh challenge from the recipient, a wallet
signature produced outside watch-only Kassiber and an explicit binding to the
statement and expiry. Exchange balances would require authenticated source
records. A funding history additionally requires a defined provenance policy,
record coverage and a date. Keep those claims independently verifiable
and disclose only what the recipient needs. None follows from a ledger proof.
