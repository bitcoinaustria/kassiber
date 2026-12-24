# kassiber-verify

A standalone Rust verifier. Copy the library with its license and lockfile.
It has no book, network, tax engine or signing service dependency.

## Export verification

Build with `default-features = false, features = ["ledger", "qr"]`.
Use `carried::verify_export_pdf(bytes)` for a normal report PDF. For an original
companion PNG, extract `carried::export_png_receipt(bytes)`. An empty result
means no proof. Pass a nonempty receipt to `local::ExportProof::from_receipt`
and call `compare` with the recipient-selected file or directory. For an
unsigned code, `local::compare_code` streams the selected file or directory
up to 128 MiB. Check the visible QR against the verified receipt's
`report.code` whenever both are present. Web callers
use `ledger::verify_export`, compare the decoded QR to `report.code`, then
stream the selected export through ExportCheck before reporting a match.
KEXPORT1 proves processing of the matching bytes. An optional
`report.calculation` carries independently computed totals. Compare them
with the figures visible in the report. Legacy calculation-only files use
`ledger::verify_ledger` or `ledger_pdf::verify_ledger_pdf`. The APIs return
JSON with the verified journal, program image ID and an optional release.
A null release means an unsigned development image. The verifier retains
the previous export image and the original calculation-only image for
older files. For a signed result require a non-null release. Never use a QR comparison as a fallback
for a failed calculation. See [the precise claim and build steps](../../docs/reference/calculation-proofs.md).

KPROOF1 starts with ASCII KPROOF1 and LF. Each of the next four fields has
a little-endian u32 byte count. They contain the 32-byte image ID, release
manifest, SSH signature and exact public JSON journal in that order. The
remaining bytes encode a RISC Zero 3.2 succinct receipt for ReceiptClaim
using bincode 1.3 fixed-width little-endian encoding without trailing bytes.
The verifier requires successful unconditional execution and compares the
original file code. This crate reconstructs only the legacy template.
For current reports, the separate `kassiber-proof` reader in `kassiber-reports`
adds PDF reproduction and checks three realized totals in eligible PDFs,
workbooks and CSV archives. Its `checked.calculated_fields` lists the matches.
Test receipts use a synthetic CSV and a fictional BTC purchase and sale. No production signing secret or test trust root ships.

## Universal file comparison

The public transport is `https://kassiber.app/verify/#` followed by the
offline payload. HTTP requests omit the fragment. Only accept this exact
prefix or bare data. Never navigate to an address from a decoded image.
Scanner software, extensions, page scripts and browser history may see
the full URL. The hosted verifier removes it from the address bar on load.

Use `export::ExportCheck::create(folder, &nonce, labels)` with a fresh
16-byte random nonce to issue a code, or `ExportCheck::parse(text)` to
compare. Supply file bytes to `update` in chunks, then call `end_file("")`
for a single file or `end_file(relative_path)` per folder member. Call
`finish()` to create or compare. Only a successful comparison with the
original establishes a match. Anyone can replace both a QR and the file.
No key, zero-knowledge calculation or issuer signature is involved here.

The ASCII prefix `KFILE1.` precedes unpadded base64url of header || digest.
Header is mode (one byte, 0 file or 1 folder), nonce and ASCII
`country|kind|version|commit`. Use `|||` to disclose no labels. The
labels are untrusted and independent of file contents. Digest is SHA-256
of `Kassiber/file-check/1` followed by a zero byte, length-prefixed header
and each length-prefixed UTF-8 path followed by SHA-256 of that file.
All lengths are byte counts encoded as u32 big-endian. Members are sorted
by path bytes. A single file uses the empty path. A folder uses slash
separators and excludes the root name, empty directories and filesystem
metadata. Up to 100,000 files with paths of at most 4,096 bytes are supported.
For opaque archives, compare the exact original bytes without extracting.

## Embedded PDF comparison

Enable the `qr` feature. For a self-check call `pdf::embedded_code(bytes)`
and then `pdf::compare_pdf(&code, bytes)`. Extraction alone only parses a
code. When the recipient has a separate page QR, supply that value directly
to `compare_pdf`. Never replace it with a value from the PDF on failure.
A separately saved PNG is KFILE1 and compares every byte of the final PDF
like any other file.

KPDF1 uses a KFILE1 single-file header and digest with a distinct prefix.
The file input to the inner SHA-256 is the ASCII domain
`Kassiber/pdf-check/1` followed by a zero byte, the unsigned 64-bit big-endian
slot offset, all bytes before the slot and all bytes after it. The 4096-byte
slot begins with `%KassiberPDF1 ` and the bare code. It must start in the
last 6144 bytes. The entire slot must equal the canonical content stream
generated in `src/pdf.rs`, including QR modules, placement and padding.
Keep the QR encoder version and rendering stable for KPDF1 readers.
A changed stream format needs a new version. The writer reserves that
space in a final PDF update before calling `pdf::fill_slot`. The reader
does not parse or execute PDF content. A match says nothing about whether
a viewer displays the QR or what a malicious author put into the document.

## What a successful KZ 174 proof means

Someone knew eight unsigned 64-bit cent values (zero padding allowed) and a
16-byte private tag whose commitment matches the QR context. The eight values
sum to the displayed total. This is a **very narrow** statement. Without a
previously fixed commitment or a separately checked bundle, anyone can pick
a total and choose one value equal to it. Never treat a green sum check as
evidence of an official installation or a correct tax return.

The prover chooses the labels, PDF and inputs. The circuit does not parse a
PDF or CSV, enforce tax classification, prove completeness or bind a person
to a report. A PDF match means byte equality with the prover's chosen file.
It says nothing about whether the visible text agrees. A prover can replace
both the document and its proof. A verifier comparing an existing proof to
a different document will detect the change.

## Use

Run these in the copied directory with Rust 1.99 or later.

    cargo test --locked --release
    cargo test --locked --release --features prove,scan
    cargo test --locked --release --no-default-features --features qr,scan

Add a path dependency on this directory in a consuming application. Pass
a locally trusted, binary Groth16 verification key separately from QR data.

```rust
use kassiber_verify::verify;

fn check(key: &[u8], qr_text: &str, pdf: &[u8]) -> Result<u64, &'static str> {
    let checked = verify(key, qr_text)?;
    if !checked.matches_pdf(pdf) {
        return Err("different PDF");
    }
    Ok(checked.claim().total_cents)
}
```

- `kz174` (default) contains the experimental sum proofs. The ledger verifier is a separate feature.
- `qr` adds `export::qr_modules`, the dark modules of a code's QR image.
- `scan` adds decoding of a single grayscale QR image, at most 4096 pixels
  per side and 4,194,304 pixels total. Raw text is limited to 512 bytes.
- `web` exposes calculation, file, PDF and QR functions via wasm-bindgen.
  Release returned objects with `free()`. The public Astro verifier uses
  `--no-default-features --features web` and ships no research proof keys.
- `prove` adds single-party setup and local proof generation. Only load
  trusted parameters. A fresh setup gives a different key. Setup integrity
  is critical to soundness and this experiment has no audited ceremony.
  The companion dev/report-proof tool in the Kassiber repository checks an
  exported bundle and independently authenticates release archives.

## KZ 174 format v1

The ASCII prefix `KZ174.` precedes unpadded base64url of the following
concatenation. All integers are big-endian. All hashes use SHA-256.

1. Header of ASCII `KZ174/1/`, year (u16), total cents (u64), 16 random
   bytes N, 32 bytes H(`KZ174/1/pdf` || N || exact PDF bytes), seven ASCII
   hexadecimal revision characters and a 1–48 byte ASCII version label.
2. 32-byte commitment H(H(header) || tag || eight ordered u64 gains).
3. 192-byte Bellman Groth16 proof on BLS12-381.

The local opener derives tag as the first 16 bytes of
H(`KZ174/1/manifest` || N || exact manifest bytes). Only the tag is used
in the circuit. Public inputs are the total and Bellman's multipacking of
the bits of H(header) || commitment. A verifier accepting a key supplied
by the QR would allow the sender to choose the statement.

The QR reveals year, amount and claimed build. Repeated copies are linkable.
The nonce varies across fresh proofs but is public. A holder can test
candidate files or bundles. Low-entropy inputs may be guessable. The
zero-knowledge property of the proof does not hide these public disclosures.

## Interoperability

The synthetic test vector in tests/data uses a base64-encoded public test
key with SHA-256 digest
`8023009fa5ff5b9dba6a52f7f77077fc5d97ba56a8eec42c427eaafdc34acc60`.
Its expected output is 2025, EUR 1.10, v1.0.0-alpha.6 and 2c9dafe.
The test setup has no Kassiber release signature. Never distribute a
release signing secret in a client.

Build the browser bindings with the wasm32-unknown-unknown target and
wasm-bindgen-cli 0.2.130. Use a new output directory.

    export RUSTFLAGS="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}/registry/src=registry"
    cargo rustc --locked --release --target wasm32-unknown-unknown --no-default-features --features web --lib --crate-type cdylib
    wasm-bindgen --target web --out-dir bindings target/wasm32-unknown-unknown/release/kassiber_verify.wasm
