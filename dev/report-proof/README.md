# Offline report proof tools

For the country-independent RISC Zero guest, local prover, signed program identity and PDF verification, see [calculation proofs](../../docs/reference/calculation-proofs.md). The older experiment below is separate.

This is a research tool outside the product workspace. Normal exports save
the same [file check](../../docs/reference/report-design.md#check-codes)
beside each report, made without this tool. Native release builds can
also create a local RISC Zero receipt on request with `--export-proof`.
The product never uses the experiment below.
The [copyable verifier](../../crates/kassiber-verify/README.md) defines
the exact statement, formats and disclosure limits. No hardware, accounts,
remote proving, government service or report registry are involved.

## Compare any export

Use this for files without a code of their own, or to compare offline. Run
`cargo build --locked --release` here. All countries, all report
types, single files of any format, original ZIPs, CSV directories and
nested evidence bundles use the same local comparison. No key setup
or tax data is needed. Save the separate QR outside the checked folder.

    tool=target/release/kassiber-report-proof
    "$tool" receipt annual.xlsx check.png
    "$tool" compare check.png annual.xlsx
    "$tool" receipt audit-dir audit-check.png --offline
    "$tool" compare audit-check.png audit-dir
    "$tool" receipt report.pdf slip.png --country de --kind tax-report --build 1.0.0-alpha.6 2c9dafe

The optional labels are public statements by the sender. They are never
inferred from a filename. The default QR encodes the website URL with the
data in its fragment. Use `--offline` to omit the URL. The generator and
scanner never contact the website. A match checks exact file bytes and,
for folders, relative paths. Empty directories are ignored. The native
tool rejects symlinks, special files and directory nesting beyond 64 levels.
Keep the original QR in a trusted channel. This unsigned check cannot prove
the producer, readiness, or calculations. It includes no file names in the QR.

## Additional Austrian sum proof

Use synthetic data. Export a final Austrian E 1kv PDF and CSV bundle for
the same year from a build containing both labels. Extract the CSV bundle
into its own directory. Keep the original PDF separate from the QR slip,
because adding the QR to the PDF would change the bytes being checked.

From this directory, with the repository's Rust toolchain, run the following
with new output paths. Setup and proving use OS randomness. After dependency
installation all operations can run offline.

    cargo test --locked --release
    cargo build --locked --release
    tool=target/release/kassiber-report-proof
    "$tool" setup test-keys
    "$tool" prove test-keys/prove.params csv-dir report.pdf slip.png
    "$tool" verify test-keys/verify.key slip.png --pdf report.pdf --bundle csv-dir

Verification accepts one cropped PNG. Omit either comparison to skip it.
Without a PDF, compare year and amount with the paper yourself. A QR alone
cannot establish that a printout matches a file. A proof under the site's
experimental key links to the web verifier. Custom setups and `--offline`
use a bare QR payload. The hosted test verifier cannot check custom keys.

A new setup works only with its own independently distributed key. The
marketing demo's pinned test key only works with its matching public proving
parameters. Use a trusted source for both. Never load parameters from the
report sender. Never accept this test key for institutional use.

## Checks outside the proof

The tool accepts the nine-table Austrian EUR layout for a full calendar year.
The synthetic export in `tests/data/austrian` comes from the reports test
book with its deliberate quarantine fixture omitted and the country set to
Austria. It is the bundle for the verifier's test vector.
It checks all nine SHA-256 digests against the exact manifest. For summary,
disposals and E 1kv Kennzahlen it checks columns and row counts too. It rejects
draft, preview and source-coverage notices, nonzero reported quarantines or
Kennzahl mismatches and inconsistent totals. Only one to eight nonnegative
KZ 174 gains in whole cents are supported. It sums the exported gain column.
Subtracting individually rounded costs from proceeds can give different
results. A mismatch or finer precision stops generation. Other tables are
bound by digest only. Extra files outside the manifest are ignored.

These file checks depend on the local reader. A remote scanner cannot infer
that they ran. The PDF is opaque. Even a matching PDF could be a draft, or
could show figures unrelated to the CSV. Existing Kassiber export admission
and review checks remain necessary. File limits are 1 MiB for the manifest,
8 MiB per CSV, 50,000 rows per parsed table, 32 MiB for the PDF and 10 MiB
for a PNG.

## Authenticate the release independently

Place the published manifest, its .sig and kassiber-cli-linux-x64.tar.gz
in one directory. The tool uses Kassiber's built-in Ed25519 trust anchor,
verifies the manifest and archive digest, then reads BUILD_INFO.json from
that archive without executing it.

    "$tool" release release-dir 1.0.0-alpha.6
    "$tool" verify test-keys/verify.key slip.png --release release-dir

For the tested Linux CLI v1.0.0-alpha.6, the release signing fingerprint is
`SHA256:UzYeHzOEIbanmYDAylIaGhI6dGFvhNOkszPXwUgzo9M` and the authenticated
commit is `deeafb90c8e32483b2ca76c0fc993e8d2c4c19a0`. The demonstration
report has the same version but a different short commit, `2c9dafe`.
The release comparison must reject it. A match only confirms equality of
the claimed version and seven-character prefix. A fork can copy both. The
release signature covers the distribution manifest, never the QR or PDF.

## Phase 1 · Report verification

Keep the first release focused on checking exports across countries and
formats. A file match, a verified release and a proven calculation are
separate results. Only claim coverage for the fields and rules actually
checked. No wallet interaction or financial eligibility check is required.

The target flow is one export, one proof. Previewing a layout, changing
options or cancelling a preview must never start a proof or create a QR.
Generate the proof locally only on export. While it runs, show progress
in the existing bottom-right notification. Offer Open there once the
export is ready. Keep a failed proof visibly distinct from a verified
result even if the user can still open the report.
There is no need for a cross-export proof cache. The sender can share the
same finished report with multiple recipients. Each recipient should be able
to verify it locally on a phone without rerunning the tax engine, installing
a prover or contacting the sender.

For printable reports, aim for a scannable QR carrying the compact proof
and public statement. Measure the encoded size and test real printouts.
If the proof needs the digital file, embed it where supported or include
it in the export package. Clearly say when a scan alone is insufficient.
Define exactly which fields or bytes the proof covers before embedding it.
Hashing a finished PDF and then stamping its hash onto it changes the PDF.
For paper, the recipient still needs to compare the verified fields with
the printout.

Prioritize recipient cost when comparing proof systems. Measure cold and
warm verification on a typical phone, including module and key loading,
QR decoding, proof verification and any file comparison. Record peak memory
and download size. Measure sender time separately, including any compression
needed for the chosen format. The existing native sum experiment gives no
phone or zkVM performance guarantee.

The following steps describe work beyond the current experiment.

1. Decide which fields an institution needs. Bind them to independently
   received evidence commitments, with a scope and period. Without an outside
   reference a prover can choose consistent fictional inputs or omit records.
2. Prove the approved calculation over those commitments. A fixed circuit can
   cover narrowly defined rules. For broader Rust logic, evaluate a local
   zkVM such as [RISC Zero](https://dev.risczero.com/) or
   [SP1](https://docs.succinct.xyz/) against a deterministic, versioned subset of
   the existing tax engine. Measure memory, proving time and phone verification
   before choosing the format. No hosted prover should receive private data.
3. Sign a versioned policy through release infrastructure, covering the full
   commit, program or circuit identifier, public fields, verifier and key
   digests, validity and revocation policy. Use audited parameters or a
   transparent proof system. Ship the trust anchor independently of reports.
4. Keep document matching distinct from computation. Generate the displayed
   values from the same public statement and offer a deterministic local
   rendering check. Preserve all draft and readiness barriers. Give external
   reviewers a self-hostable verifier and test vectors.

This can establish conformance to a published computation even if a fork
runs it. Software alone on a user-controlled machine cannot establish which
specific installation rendered a PDF. That distinction should stay visible
in any recipient-facing result.

## Phase 2 · Optional evidence for exchanges, banks and lenders

This is a design direction only. Reuse the local verifier and versioned
claims. Keep each claim independently verifiable with its own evidence,
trust anchors, scope and result. An ordinary report QR must remain usable
without disclosing wallet information or identifying a recipient.

| Recipient question | Evidence to evaluate | Limits |
| --- | --- | --- |
| Can the customer demonstrate control of this Bitcoin address? | A fresh challenge signed in an external wallet, using BIP 322 where supported. Verify the applicable script conditions, including any signing threshold. | Evidence of control for that challenge alone. Legal ownership, exclusive control and identity require separate evidence. |
| Did the controlled funds reach a threshold at a given block? | Bind control to the same distinct outputs counted against an independently authenticated unspent-output snapshot. A custodian could instead attest to an account balance at a stated time. | A snapshot cannot establish continued availability, absence of debt or that the funds were never borrowed. |
| Where did this deposit come from? | Bind the selected amount and period to reviewed flows and independently authenticated records where available. Preserve the [source-of-funds evidence grades](../../docs/reference/source-of-funds-review.md), gaps and unknown origins. | A proof of consistent arithmetic leaves declarations and unauthenticated records at their original evidence grade. |
| Does the applicant meet a lender's stated criterion? | Evaluate a specific threshold or period over evidence the lender accepts. Disclose the result and scope, with the applicant's approval. | The lender assesses completeness, liabilities and creditworthiness separately. |

For example, a bank could ask whether controlled outputs total at least
0.5 BTC at a named Bitcoin block. Aim to reveal only the answer and its
scope. A private proof would have to bind the control evidence and the
unspent amounts to the same outputs without revealing their identifiers.
A raw wallet signature or a user-supplied Merkle root alone cannot do this.
Validate the snapshot trust model and privacy on synthetic data first.

For each presentation, bind the claim to the recipient, purpose, fresh
single-use challenge, expiry, network and relevant block or period. The
recipient checks freshness and rejects reuse. Preview the exact disclosure,
use fresh commitments and keep private evidence out of URLs. Kassiber stays
watch-only. Signing happens in the user's wallet, and no spending keys,
payment signatures or central proof registry are required by Kassiber.
Verification never changes ownership, custody, tax facts or report readiness.

## Implementation references

The current implementation uses [Bellman Groth16](https://docs.rs/bellman/0.14.0/bellman/groth16/),
[BLS12-381](https://docs.rs/bls12_381/0.8.0/bls12_381/),
[quircs](https://docs.rs/quircs/0.10.3/quircs/) and
[wasm-bindgen](https://wasm-bindgen.github.io/wasm-bindgen/).
The [release instructions](../../docs/reference/prerelease-binaries.md)
describe how to verify published software independently.
