# kassiber-verify

File codes and the format of [Kassiber Proof](../../docs/reference/kassiber-proof.md).
A standalone crate: copy it with its license and lockfile. It has no book,
network, tax engine or signing service dependency, and no proof mathematics.

## Features

- `qr` adds `export::qr_modules`, the dark modules of a code's QR image, and
  the comparison inside a PDF.
- `scan` adds decoding of a single grayscale QR image, at most 4096 pixels
  per side and 4,194,304 pixels total. Raw text is limited to 512 bytes.
- `proof` adds the proof format, the check of its release signature, the
  layout of Bitcoin transactions for a proof and the runner of the local
  program.

## Reading a proof

`carried::open_pdf(bytes)` takes a report PDF apart and checks that the proof
names this very file. `carried::png_proof(bytes)` returns the proof in an
original QR image, empty if there is none. `proof::Proof::parse(bytes)` reads
it, and `proof.matches(bytes)` compares it with a separate file.

`proof.verify(mathematics)` checks the release, the program and the claims,
then hands the mathematics to the caller. `helper::verify(&proof)` runs the
program `kassiber-proof` for that. The answer is JSON: `claim`, `result` and
`release`. A null release is a development proof. Never use a matching code
as a fallback for a failed proof.

## Universal file comparison

The public transport is `https://kassiber.app/verify/1/#` followed by the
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
No key, proof or issuer signature is involved here.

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
