# Third-Party Licenses

This file is intentionally short. It records the core external projects Kassiber depends on directly and any notable license constraints worth calling out during packaging or redistribution.

It is not meant to be a hand-maintained inventory of every transitive package in every environment.

## Isolated assistant worker

[Goose OI Kit](https://github.com/aaif-goose/goose) agent and provider types
(alpha.17, Apache-2.0) provide the conversation state machine and dynamic
tool dispatch. The worker uses rmcp, Tokio, tokio-util, futures, async-trait,
anyhow and serde_json for its typed adapters and pipes. [Boa](https://github.com/boa-dev/boa)
0.21.1 (MIT or Unlicense) interprets JavaScript in a separate invocation.
The standard library and the existing Wasm interpreter cannot run JavaScript.
On systems without Linux memfd, the host reuses tempfile for a fresh
executable staging directory and cleanup. The worker dependency inventory is in `crates/oi-worker/Cargo.lock`.
Desktop notices and standalone CLI packages include the [Goose license](crates/kassiber-desktop/packaging/licenses/GOOSE-LICENSE).

| Package | Version | Role | License |
| --- | --- | --- | --- |
| `oi-kit-agent` / `oi-kit-provider-types` | alpha.17, pinned revision | Turn state machine and provider interface | Apache-2.0 |
| `rmcp` | 3.9 compatible | OI Kit tool types | Apache-2.0 |
| `tokio-util` | 0.7 | OI Kit cancellation tokens | MIT |
| `boa_engine` | 0.21.1 | Local JavaScript interpreter | Unlicense OR MIT |

## Core dependency credit

Kassiber is a Rust workspace (`crates/`, `tax-engine/core`), a native
desktop app (`crates/kassiber-desktop`, its own workspace; see
[Desktop app](#desktop-app-crateskassiber-desktop)). It depends directly on [BDK](https://github.com/bitcoindevkit/bdk)
for watch-only Bitcoin observation, [Liquid Wallet Kit](https://github.com/Blockstream/lwk)
for watch-only Liquid observation, [rust_xlsxwriter](https://github.com/jmcnamara/rust_xlsxwriter)
for XLSX exports, [Typst](https://github.com/typst/typst) for PDF exports,
SQLCipher through `rusqlite` for at-rest encryption, and the `keyring-core`
store crates for opt-in native credential storage. Python, uv and the
packages they pulled in were removed under plan 22.
The descriptor connection screen decodes webcam QR codes locally with the
operating system's detector (macOS) for descriptor, BBQR and BC-UR import.
The desktop app includes Rust keyring crates for AI-provider-key native
storage. This applies only to AI provider API keys; backend tokens, descriptors,
xpubs, blinding keys, and reveal payloads remain SQLCipher-backed.
The R1 Rust runtime reuses those explicit native stores for bound CLI
remembered unlock, with Python-compatible items in its separate namespace.
Its minimal release notifier delegates the GitHub request to the bundled CLI
sidecar rather than carrying a second HTTP client. The desktop and CLI
coordinate update-check consent revocation with an owner-only advisory lock.
Kassiber's own tax engine is a Rust crate (`tax-engine/core`, MIT);
the rows below list the direct Rust dependencies, and the root `Cargo.lock` is
the transitive inventory.
The development and CI proof tool [Verus](https://github.com/verus-lang/verus)
(MIT) uses [Z3](https://github.com/Z3Prover/z3) (MIT) to prove arithmetic
properties that Rust's type system alone cannot express. The
[pinned archives](dev/verus/releases.sha256) are installed separately for
development. Neither tool ships in Kassiber.

[Kassiber Proof](docs/reference/kassiber-proof.md) lives in its own program,
`crates/kassiber-proof`, with its own `Cargo.lock`. It uses
[Jolt](https://github.com/a16z/jolt) (MIT or Apache-2.0) and
[Akita](https://github.com/LayerZero-Labs/akita) (MIT or Apache-2.0) as the
proof system, a16z's fork of [arkworks](https://github.com/a16z/arkworks-algebra)
(MIT or Apache-2.0) for curve arithmetic, bincode and postcard (MIT or
Apache-2.0) for bounded encodings and tempfile for the public tables. The
standard library provides no zero-knowledge virtual machine. To check a
wallet's signature and derive its addresses, the source-of-funds program uses
Jolt's own secp256k1 arithmetic (`jolt-inlines-secp256k1`, MIT or Apache-2.0),
the only one the virtual machine runs fast, and RustCrypto's `ripemd` and
`sha2` (MIT or Apache-2.0) for RIPEMD-160 and SHA-512, which neither Jolt nor
the standard library has. Its tests derive the same keys with `bitcoin`
(CC0-1.0), which Kassiber already ships. The tax program
links [ZeroOS](https://github.com/LayerZero-Labs/ZeroOS) (MIT or Apache-2.0)
and [musl](https://musl.libc.org) (MIT) as its C library. The proof programs
travel inside every proof. The browser build applies
`crates/kassiber-proof/browser/akita-32-bit.patch` to Akita.
`crates/kassiber-verify` reads the file format with miniz_oxide (MIT, Zlib or
Apache-2.0) for the compressed program and ssh-key (Apache-2.0 or MIT) for
offline SSH signatures. quircs (MIT) reads QR codes and qr_code (MIT or
Apache-2.0) writes them.

The private custody fusion probe reuses this existing tax-engine crate through
a development dependency; this adds no external package or runtime dependency.
The native journal pre-build reuses Kassiber's transfer crate for component
normalization, revisions, activation and evidence commitments. This internal
dependency adds no third-party package.
The Kassiber-maintained [RP2 fork](https://github.com/bitcoinaustria/rp2), which the engine replaced,
is no longer a dependency: the engine's tests read fixtures it once produced.
Rust storage also uses the existing internal `kassiber-pydecimal` crate for
legacy Liquid fingerprint arithmetic and native file-import amount/pricing normalization; this adds no third-party package.
Historical report reads reuse the internal `kassiber-wallets` resolver to
preserve profile scoping and ambiguous-label refusals. This adds no external
package or license; existing descriptor-library versions remain unchanged.
Transfer authoring reuses it for exact BTC-to-msat conversion and the existing
locked `bitcoin_hashes` SHA-1 implementation for Python-compatible UUIDv5 review
identities; the standard library has no SHA-1 implementation. Canonical
commitments reuse the internal custody and `kassiber-pyjson` crates.
Journal persistence reuses the same locked `bitcoin_hashes` SHA-1 primitive
for filed-impact UUIDv5 identities, the store's bundled SQLCipher driver,
and the internal rates timestamp parser. No package version changes.
The unregistered transfer review harness links the existing internal journal
assembler directly to the case reader. This adds no external package or license.
Review operation digests reuse the same locked `bitcoin_hashes` SHA-256 primitive.

The optional local node supervisor reuses the locked `sha2`, `tar`, `flate2`
and `zip` crates for digest checks and extracting allowlisted archive members.
It reuses the locked `serde` and `serde_json` for typed background requests
and progress snapshots because the standard library lacks a JSON codec.
It uses the locked `getrandom` for session and folder identifiers and private SOCKS port
selection because stable Rust lacks a portable OS randomness API.
It uses `nix` for Unix free-space checks and graceful shutdown. The Rust
standard library lacks these operations. No external package version changed.
[Bitcoin Core](https://github.com/bitcoin/bitcoin) (MIT) is downloaded on
request and is distributed separately from Kassiber. The optional
[Tor Expert Bundle](https://www.torproject.org/download/tor/) is downloaded
directly from the Tor Project. The upstream archive contains its license
notices in `docs/`, including `docs/lyrebird.txt` for the optional obfs4
bridge transport. Neither application ships inside Kassiber.

> Inherited from `t3code/r4-12-persist-accept@7536e8214`; pending r10 verification.
Persistence tests enable the existing store `test-hooks` feature's rusqlite
authorizer to inject real PRAGMA refusals through its safe API. The standard
library cannot inject SQLite authorization errors; no package or lockfile
version changes are needed, and ordinary builds do not enable these hooks.
The Rust setup services reuse the internal store, envelope, and Python-compatible
JSON/text crates for existing book formats. Network partitions add `age` for
the existing passphrase-encrypted backup format and `tar` for its archive;
the standard library and existing workspace code provide neither format.
The Rust backup service reuses those same locked `age` and `tar` crates for
Python-compatible `.kassiber` archives. In-process passphrase encryption avoids
passing secrets to a child process; recipient mode retains Python's fixed
`age`/`rage` invocation. No registry version or checksum changes.
Import rollback reuses the locked `sha2` 0.11 to bind confirmation to
the reviewed rows. Rust's standard library has no stable cryptographic digest.
Desktop backup previews also reuse the locked `sha2` 0.11 staging digest and
`getrandom` 0.4.3 preview capabilities; the standard library provides neither
SHA-256 nor a portable cryptographic random-byte API.
They reuse SHA-256, UUID parsing, temporary-file publication and the existing
lookaround regex engine for Python's public-watch-material projection.
Machine preferences also reuse `tempfile` in storage at runtime to atomically
publish private files; the standard library has no private temporary-file
allocator with automatic cleanup.
The Rust secrets lifecycle reuses `tempfile` for private credential-migration
staging and `zeroize` for transport copies. It directly uses the already locked
`getrandom` version for credential enrollment and invalidation generations;
the standard library has no portable cryptographic random-byte API.
Report CSV publication shares that storage helper. CLI publication tests reuse
the same pinned `tempfile` crate for disposable directories and cleanup; no
third-party package or runtime requirement is added.

| Package | Version policy | Role | License |
| --- | --- | --- | --- |
| `qr_code` and `miniz_oxide` | `=2.0.0` and `0.8.9` (both already locked) | Encode the check code beside each report export as an offline QR image, in the backend and, for saved transaction confirmations, the desktop. Rust's standard library has neither a QR encoder nor DEFLATE. The salt reuses `getrandom` and the checksum `sha2` and `base64`. Tests read codes back with the already locked `quircs` | MIT OR Apache-2.0 / MIT OR Zlib OR Apache-2.0 (`miniz_oxide`) / MIT (`quircs`) |
| `png` / `fdeflate` / `quircs` | `0.18.1` / `0.3.7` / `0.10.3` | Decode original export PNGs and their QR codes offline in the desktop verifier and export tests. The standard library provides neither decoder. | MIT OR Apache-2.0 / MIT OR Apache-2.0 / MIT |
| libfido2, libcbor, OpenSSL, `hidapi` | Linux system ABI 1, macOS static libfido2 1.17.0, libcbor 0.13.0, OpenSSL 3.6.3 and hidapi 2.6.7 | USB CTAP2 with hmac-secret and signed assertions requires native HID and crypto APIs. Static linking keeps the signed Mac app independent of writable package-manager directories. See [packaged notices](crates/kassiber-desktop/packaging/licenses/). | BSD-2-Clause, MIT, Apache-2.0, MIT and BSD-style |
| `windows-sys`, `minicbor`, `p256`, `base64` | already locked 0.61, 2, 0.13.2, 0.22 | Windows WebAuthn handles external USB verification. Standard Rust lacks the OS bindings, COSE decoding, ES256 verification and base64url challenge encoding. | MIT OR Apache-2.0 for windows-sys, p256 and base64, BlueOak-1.0.0 for minicbor |
| `getrandom` | `0.4.3` (exact) | OS randomness for check-code salts, Rust credential enrollment, invalidation generations and backup preview capabilities, the provider broker's tool-call ids, bridge pipe names and private temporary-directory names, managed Core data folder identifiers, and single-use Bitstamp API request nonces | MIT OR Apache-2.0 |
| `bdk_wallet` | `=3.2.1` | Native in-memory watch-only wallet state and indexing, behavior pinned by the bdkpython-era goldens; standard library and descriptor parsing alone cannot reproduce BDK's update model. No BDK storage or connector features | MIT OR Apache-2.0 |
| `bdk_chain` | `=0.23.4` | Native graph, chain checkpoints and changeset merging; fetched data comes through Kassiber's consent-bound clients | MIT OR Apache-2.0 |
| `bdk_core` | `=0.6.4` | Exact BDK script requests, transaction updates and confirmation anchors; keeps the native observer's update contract pinned by the recorded goldens | MIT OR Apache-2.0 |
| `ahash` | `0.8.12` (transitive) | BDK's pinned graph/index hash tables require this hasher; selected by the matching SDK rather than a new application API | MIT OR Apache-2.0 |
| `hashbrown` | `0.14.5` (transitive) | BDK's pinned chain/index implementation requires these hash tables; replacing them would fork the reference SDK | MIT OR Apache-2.0 |
| `base64` | `0.21.7` (transitive) | BDK's pinned core serialization dependency; kept alongside existing 0.22 to preserve the matching SDK without patching it | MIT OR Apache-2.0 |
| `lwk_wollet` | `=0.20.0` (exact, default features off) | Native watch-only Liquid wollet state, unblinding and gap discovery, behavior pinned by the Python `lwk`-era vectors; its Electrum, Esplora, Waterfalls, registry and price clients are compiled out and chain data arrives through `kassiber-net` | MIT OR BSD-2-Clause |
| `lwk_common` | `=0.20.0` (exact, default features off) | LWK's network parameters and store traits; no SQLite or network feature | MIT OR BSD-2-Clause |
| `lwk_registry` | `0.20.0` (transitive, `client` feature off) | Required by `lwk_wollet` 0.20 for asset-registry types; its `reqwest` client is compiled out, and `crates/net/tests/dependencies.rs` fails if the feature appears | MIT OR BSD-2-Clause |
| `bitcoin_hashes` / `bitcoin-internals` | `1.2.0` / `0.6.0` (transitive) | The hash and internals crates `elements` 0.27 builds on, alongside the 0.14 line `bitcoin` 0.32 uses | CC0-1.0 |
| `aes-gcm-siv`, `fxhash`, `qr_code`, `bmp-monochrome`, `regex-lite`, `tokio-macros` | locked transitive | LWK's own store encryption, hashing, QR, parsing and runtime-macro dependencies. Wallet tests reuse the QR encoder for image round trips. In the backend, `tokio` has no `net` feature in this tree | MIT OR Apache-2.0 / MIT (`bmp-monochrome`, `tokio-macros`) |
| `bip39` | `=2.2.2`, no default features (already locked through LWK) | The BIP39 English word list, so the workbook reader can recognise a recovery word list in an attached file and mask it; Kassiber is watch-only and never derives or keeps a seed | CC0-1.0 |
| `bitcoin_hashes` | `0.14` (already locked) | Python-compatible UUIDv5 review identities using the existing SHA-1 primitive | CC0-1.0 |
| `bitcoin` | `0.32` | Native watch-only BIP32 derivation, key validation, scripts and addresses, including synthetic regtest addresses in managed node tests. Custody also reads the payout address a platform row names into its output script. Cryptography and Bitcoin encodings have no standard-library equivalent | CC0-1.0 |
| `miniscript` | `12` | Native Bitcoin descriptor grammar, multipath expansion and script derivation; avoids a handwritten script interpreter | CC0-1.0 |
| `elements-miniscript` / `elements` | `0.5` / locked transitive `0.27` (the line LWK 0.20 uses) | Liquid descriptor grammar, SLIP-77 blinding and confidential address derivation; avoids reimplementing confidential address cryptography | CC0-1.0 |
| `secp256k1` / `secp256k1-zkp` | locked transitive | Bitcoin and Liquid public-key operations used by the descriptor libraries; no signing or broadcast API is exposed by Kassiber | CC0-1.0 |
| `regex` | `1` | Bounded non-backtracking descriptor token and wallet-export syntax normalization; already used transitively by backend redaction | MIT OR Apache-2.0 |
| `rust_xlsxwriter` | `0.102.0` (exact, optional features off) | In-memory native XLSX reports, styles and cached formulas; OOXML rendering is unavailable in the standard library | MIT OR Apache-2.0 |
| `csv` | `1.4` (already locked through Typst) | Parse quoted records and multiline fields in a verified summary. The export writer only encodes CSV and Rust's standard library has no CSV reader. | Unlicense OR MIT |
| `zip` | `9.1.3` (exact, default features off, `deflate`) | Workbook container, in-memory repair of row heights and bounded reading of verified CSV and XLSX archives and desktop workbook previews. The proof reader reuses roxmltree for numeric cells and base64 and miniz_oxide for PDF replay. | MIT |
| `zlib-rs` / `zopfli` | locked transitive `0.6.8` / `0.8.4` | Writer's pure Rust DEFLATE backends; no system zlib dependency | Zlib / Apache-2.0 |
| `typed-path` / `nix` | locked transitive `0.13.0` / `0.31.3` | ZIP path types and platform support; renderer uses only RAM buffers | MIT OR Apache-2.0 / MIT |
| `crc32fast` / `simd-adler32` | locked transitive `1.5.3` / `0.3.10` | ZIP/compression checksums; updates required by the cached Zopfli dependency | MIT OR Apache-2.0 / MIT |
| `roxmltree` | `0.21` (already locked through Typst) | Read-only parsing of saved desktop workbook previews and ISO 20022 camt.053 bank statements with DTDs refused and a node limit; no entity resolver, no file or network access. The standard library has no XML parser | MIT OR Apache-2.0 |
| `typst` / `typst-layout` / `typst-pdf` / `typst-svg` | `=0.15.1` (exact, default features off) | Layout, PDF output and in-memory page previews for the shared report design (plan 21). A sealed in-memory world: embedded templates and fonts, no package resolver, system font scan, file access or network; the standard library has no layout or PDF engine | Apache-2.0 |
| `time` | 0.3 (already locked) | Calendar validation for host-rendered documents and RFC 3339 parsing for the host. Rust std lacks these calendar and timestamp parsers. | MIT OR Apache-2.0 |
| `chacha20poly1305` | 0.10.1 (already locked) | XChaCha20-Poly1305 authenticates each extension record under an independent random key and wraps the database factor for a second FIDO2 credential. The standard library provides no authenticated cipher. The host reuses base64 for binary fields. | Apache-2.0 OR MIT |
| `wasmi` and `wasmparser` | 1.1.0 and 0.239.0 (already locked) | Direct use for offline extension validation and fuel-limited interpretation. Rust has no standard WebAssembly runtime. The SDK and host reuse locked serde, serde_json, base64, sha2, time, num-bigint and tempfile. The desktop shares the SDK types and base64 codec, and the daemon reuses the isolated host. The host reuses getrandom 0.4.3 for OS-generated history identifiers, record keys and Windows sandbox identities. The standard library lacks a stable secure random source. The host uses kassiber-backup for authenticated age encryption and zeroize to clear sensitive buffers. The host reuses kassiber-ipc and its locked libc bindings for isolated child launches and Linux seccomp. No new external packages. | MIT OR Apache-2.0 (wasmparser also Apache-2.0 WITH LLVM-exception) |
| `image` / `quircs` / `num-derive` | 0.25.10 (already locked) / 0.10.3 / 0.4.2 | Offline PNG and JPEG reading and QR decoding for public wallet exports. The standard library and QR encoder cannot decode them. The reader reuses serde, zeroize and the existing IPC sandbox. | MIT OR Apache-2.0 / MIT (see notice below) / MIT OR Apache-2.0 |
| Typst's transitive crates (`krilla`, `hayro-*`, `rustybuzz`/`ttf-parser`, `icu_*`, `image`, `tiny-skia`, `wasmi`/`wasmparser` and others; 216 locked packages) | locked transitive | Text shaping, Unicode segmentation, image decoding and PDF writing inside the engine; Kassiber exposes no plugin, image-file or font-file input | mostly MIT OR Apache-2.0; also Apache-2.0, MIT, Unicode-3.0 (`icu_*`, `zerovec`, `yoke`, `litemap`), BSD-2-Clause (`arrayref`, `kamadak-exif`, `mutate_once`), BSD-3-Clause (`tiny-skia`), Zlib (`slotmap`), Apache-2.0 WITH LLVM-exception (`wasmparser`, `ar_archive_writer`), 0BSD OR CC0-1.0 (`roman-numerals-rs`), Unlicense OR MIT (`csv`, `byteorder-lite`) |
| `keyring-core` | `1.0.0` | Rust trait layer for desktop AI-provider storage and runtime CLI remembered unlock; no standard-library native credential API | MIT OR Apache-2.0 |
| `apple-native-keyring-store` | `1.0.0` | macOS Keychain backend for AI provider API keys and opt-in database passphrase remember-unlock | MIT OR Apache-2.0 |
| `windows-native-keyring-store` | `1.0.0` | Windows user-scope credential backend for AI provider API keys and Python-compatible CLI remembered unlock | MIT OR Apache-2.0 |
| `zbus-secret-service-keyring-store` | `1.0.0` | Explicit Linux Secret Service backend for AI provider API keys and Python-compatible CLI remembered unlock; runtime use is isolated behind `kassiber-secrets/native-keyring`, keeping D-Bus/Tokio out of core-only builds; avoids kernel-keyutils fallback | MIT OR Apache-2.0 |
| `num-bigint` / `num-integer` / `num-traits` | `0.4` / `0.1` / `0.2` | Arbitrary-precision coefficients for the CPython-compatible decimal type (`crates/pydecimal`) the tax engine and the backend crates share, and Python's unbounded ints in `crates/pyjson` | MIT OR Apache-2.0 |
| `serde` / `serde_json` | `1.0.228` / `1` | JSON request/response documents and storage manifests at the tax and custody Python boundary; wallet CLI config intake reuses the locked arbitrary-precision parser because the standard library has no JSON parser; persisted Python text uses `kassiber-pyjson`; custody enables arbitrary integers and correctly rounded float parsing; its CPython codec preserves raw object order; the existing `raw_value` feature retains unported local snapshot fragments during the typed migration, with no new package or lockfile dependency | MIT OR Apache-2.0 |
| `fancy-regex` | `0.20` | Backtracking regexes (over `regex-automata`/`regex-syntax`) for redaction and partition public-watch-material projections, which need lookbehind and lookahead; local attachment filename sanitization reuses the same frozen CPython Unicode class; the provider broker's JavaScript-compatible error redaction needs its backreference | MIT |
| `age` | `0.12` | In-process streaming passphrase encryption for partition and `.kassiber` backups, compatible with Python's pyrage format | MIT OR Apache-2.0 |
| `tar` | `0.4`, default features off (no extended-attribute support) | Partition and `.kassiber` archive encoding/reading; the latter retains Python's count-only attachment manifest | MIT OR Apache-2.0 |
| `rustls` / `rustls-webpki` | `0.23` / locked transitive | TLS and certificate/hostname verification over `kassiber-net`'s guarded stream; the standard library has no TLS implementation. Automatic networking is never delegated to a client SDK | Apache-2.0 OR ISC OR MIT / ISC |
| `ring` / `untrusted` | locked transitive | rustls's explicitly selected cryptographic provider and bounded cryptographic input parsing; no new system TLS library | Apache-2.0 AND ISC / ISC |
| `rustls-pki-types` | locked transitive | PEM/DER parsing for immutable consent-bound trust snapshots; unavailable in the standard library. Roots come from `SSL_CERT_FILE`, a host bundle file, or `webpki-roots`, never from a platform-store loader | Apache-2.0 OR MIT |
| `webpki-roots` | `1` | Embedded Mozilla CA fallback matching the frozen Python certifi bootstrap's intent, without downloading roots at runtime | CDLA-Permissive-2.0 |
| `httparse` | `1.10` | Mature bounded HTTP/1.1 header parser; a full HTTP client could introduce an ungated connector | MIT OR Apache-2.0 |
| `url` / `idna` / `idna_adapter` | `2.5` / locked transitive / `~1.0`, default features off | URL and redirect-origin parsing without DNS; the adapter's ASCII-only mode enforces reviewed A-label host identities without pulling in ICU4X | MIT OR Apache-2.0 |
| `form_urlencoded` / `percent-encoding` / `utf8_iter` / `smallvec` | locked transitive | URL query/escape parsing and IDNA ASCII validation support | MIT OR Apache-2.0 |
| `mail-parser` / `encodify` / `hashify` / `simdutf8` | `1.0.5` / `1.0.3` / `0.3.2` / `0.1.5` | Offline MIME parsing and transfer decoding of selected purchase emails | MIT OR Apache-2.0 |
| `base64` | `0.22` | Explicit HTTP proxy Basic authentication, Kraken secret decoding and Coinbase API key and JWT encoding | MIT OR Apache-2.0 |
| `p256` | `0.13.2` (already locked) | Coinbase App requires ES256 JWTs for read-only API requests. Rust's standard library and the Bitcoin libraries do not provide P-256 signing. Uses RustCrypto's ECDSA and key decoders. | Apache-2.0 OR MIT |

| `rusqlite` / `libsqlite3-sys` | `0.44.0` (exact) / locked transitive | Existing-book Rust runtime; SQLite's backup/transaction APIs and bundled SQLCipher are unavailable in the standard library | MIT / MIT (bindings) |
| `sqlcipher-src` | `421.0.0` (locked transitive of `libsqlite3-sys`) | The C source `libsqlite3-sys` compiles: SQLCipher 4.21.0 on SQLite 3.54.1, byte-identical to the amalgamation the official `v4.21.0` tag generates. Its LibTomCrypt files are not compiled. Version 422 is locked for `sqlite-wasm-rs`, a WebAssembly-only dependency no Kassiber build compiles | MIT (crate); public domain (SQLite), BSD-3-Clause (SQLCipher community); public domain or WTFPL (LibTomCrypt, unused) |
| `openssl-src` / `openssl-sys` | locked transitive | Vendored SQLCipher crypto on Linux/Windows avoids an undeclared system OpenSSL runtime; macOS selects CommonCrypto | Apache-2.0 / MIT |
| `sha2` | `0.10` (custody), `0.11` (storage, attachments, backup staging and the provider broker) | Persisted custody evidence/observation commitments, Python-compatible project/schema/remembered-account digests, managed attachment hashes, desktop restore staging commitments and the provider broker's Codex tool-catalog fingerprint; unified with native Secret Service's RustCrypto generation; no standard-library cryptographic hash | MIT OR Apache-2.0 |
| `ssh-key` / `signature` | `=0.6.7` / `=2.2.0`, default features off, `alloc` and `ed25519` only | In-process `verify-download` signature check replacing the `ssh-keygen -Y verify` subprocess: the SSHSIG signed-data encoding and Ed25519 verification. Kassiber keeps OpenSSH's own armour and field parsing, which the crate's stricter PEM decoder does not reproduce. No key generation, encryption, RSA, ECDSA or I/O | Apache-2.0 OR MIT |
| `plist` | `=1.10.3`, default features off, already locked through Typst's syntect | `kassiber-release`'s macOS steps: reads the entitlements and provisioning-profile property lists Apple's tools print | MIT |
| `ed25519-dalek` / `ed25519` / `ssh-encoding` / `ssh-cipher` / `pem-rfc7468` / `base64ct` | locked transitive (`2.2.0` / `2.2.3` / `0.2.0` / `0.2.0` / `0.7.0` / `1.8.3`) | ssh-key's Ed25519 verifier (canonical-scalar checking, as OpenSSH 10.6 verifies) and its wire, cipher-name and PEM support | BSD-3-Clause / Apache-2.0 OR MIT |
| `zeroize` | `1` | Erases application-owned passphrase, fd input, Smart Import intake, key-literal and decoded exchange credential buffers on drop, including error paths | MIT OR Apache-2.0 |
| `nix` / `libc` | `0.30` / `0.2` | OS-account-home/uid lookup, no-follow file flags, descriptor-relative Smart Import directory iteration unavailable in the standard library, exclusive atomic storage publication unavailable in the standard library, consuming raw passphrase fds without assuming a valid Rust descriptor, test-only journal-loader process CPU timing, and the provider broker's SIGTERM to a tracked agent, errno names and executable lookup | MIT / MIT OR Apache-2.0 |
| `windows-sys` | `0.61` | Windows AppContainer launch, job limits and broker process-tree cleanup via kassiber-ipc, native ownership SID checks, stable AppData, Python-compatible file identity and the per-user Startup Apps entry. Kassiber paths reuses the locked `tempfile` crate and these bindings for write-through publication of extension histories and exports. Rust's standard library lacks write-through rename, AppContainer, SID and registry APIs. | MIT OR Apache-2.0 |
| `rpassword` | `7` | Restoring no-echo controlling-terminal passphrase prompt; the standard library has no portable terminal echo control | Apache-2.0 OR MIT |
| `toml_edit` | `0.25`, parse only (dev only) | Parse Cargo dependency, feature, patch/replace and source policy in the network chokepoint regression scanner; the standard library has no TOML parser, and line matching missed valid Cargo syntax | MIT OR Apache-2.0 |
| `tempfile` | `3` | Private partition staging and atomic publication of exports and machine preferences; disposable Rust unit-test books, metadata and ownership namespaces | MIT OR Apache-2.0 |
| `flate2` | `1.1.9` (exact; pure Rust backend) | Inflate local Kraken and generic-ledger XLSX ZIP members without extracting files or starting a subprocess, and (test-only, `kassiber-envelope`) the locked gzip redaction corpora; the standard library has no DEFLATE decoder | MIT OR Apache-2.0 |

| `bitcoin_hashes` | `0.14.101` | HASH160/SHA-256 for replaying legacy public HTLC witness evidence; std and existing SHA-256 code do not provide RIPEMD160. Pure hashing only; no transport or key handling | CC0-1.0 |

### QR decoder

The `quircs` distribution includes this notice in its LICENSE file.

    Copyright (C)
    2010-2012 Daniel Beer <dlbeer@gmail.com>
    2020 Friedel Ziegelmayer <me@dignifiedquire.com>

    Permission to use, copy, modify, and/or distribute this software for
    any purpose with or without fee is hereby granted, provided that the
    above copyright notice and this permission notice appear in all
    copies.

    THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL
    WARRANTIES WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED
    WARRANTIES OF MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE
    AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL
    DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR
    PROFITS, WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER
    TORTIOUS ACTION, ARISING OUT OF OR IN CONNECTION WITH THE USE OR
    PERFORMANCE OF THIS SOFTWARE.


## Desktop app (`crates/kassiber-desktop`)

The desktop app is a native Rust UI built with [Rune](https://github.com/anomalyco/rune)
(MIT, pinned by git revision). It is its own Cargo workspace with its own
`Cargo.lock`, which keeps Rune and its graphics stack out of the backend's dependency tree.
The app talks to the bundled `kassiber` binary over the daemon's JSONL protocol.
The desktop reuses the locked `tempfile` crate (MIT OR Apache-2.0) to stage
receipt PDFs and public descriptor files privately and publish them without replacing existing files.
The standard library lacks a portable no-replace rename. File-drop tests
also use its temporary directory guard.
Rune uses an explicit feature list for native graphics, text, accessibility, file dialogs
and image decoding. The graph compiles its custom WGSL shaders through Rune. Development
and tests also enable headless inspection. Distributed builds disable agent tooling.
The app embeds DM Sans and JetBrains Mono (SIL OFL 1.1,
`crates/kassiber-desktop/assets/fonts/`) and Lucide icon outlines (ISC).
Rune's optional embedded fonts are disabled. The [desktop license directory](crates/kassiber-desktop/packaging/licenses/)
contains the Lucide and Rune notices, the BSD-3-Clause notice for Rune SVG and the
Apache-2.0 license for the Highlights code included by Rune.
It also holds the notices of `minicbor`, `async-hwi`, `serialport` and of the HIDAPI C library that
`hidapi` builds in. HIDAPI is used under its BSD-style license.

| Package | Version policy | Role | License |
| --- | --- | --- | --- |
| `rune` / `rune-kit` / `rune-markdown` / `rune-notify` | git `e63ebe8` (exact) | Windowing, layout, text, Markdown, GPU rendering, accessibility, widgets, file dialogs and OS notifications | MIT |
| `bytemuck` | `1.25` | Vertex and uniform uploads for the transaction graph on Rune's compositor device | Zlib OR Apache-2.0 OR MIT |
| `csv-core` | `0.1.13` | The report reader's CSV parser with fixed field buffers so preview limits apply before allocating a row | Unlicense OR MIT |
| `zip` / `roxmltree` | `=9.1.3` / `0.21` | Reuse the report libraries for bounded local CSV bundles and Excel sheets. The standard library has no ZIP or XML parser. | MIT / MIT OR Apache-2.0 |
| `serde` / `serde_json` | `1` | The daemon's JSONL protocol and the app's preference files | MIT OR Apache-2.0 |
| `base64` | `0.22` | The shared extension SDK encodes package and form bytes for the daemon | MIT OR Apache-2.0 |
| `keyring-core`, `apple-native-keyring-store`, `windows-native-keyring-store`, `zbus-secret-service-keyring-store` / `zeroize` | `1.0` / `1.8` | The same native credential stores and versions as the backend and the earlier Tauri desktop, so items they wrote keep working; passphrase buffers are cleared | MIT OR Apache-2.0 |
| `ur` / `minicbor` | `=0.5.2` / `2` | BC-UR animated QR codes of public wallet exports (`crates/qr-frames`, used by the scanner and the sandboxed export reader): checksummed words, fountain-coded frames, and the CBOR records in them. Neither the standard library nor the existing decoders read them; `ur` already needs `minicbor`. No I/O. `minicbor` also writes and reads a Jade's USB messages; the matching `async-hwi` feature would add an HTTP client and the unmaintained `serde_cbor`. | MIT / BlueOak-1.0.0 |
| `miniz_oxide` | `0.8.9` (already locked) | Raw DEFLATE for BBQR frames (`crates/qr-frames`); the standard library has no inflater | MIT OR Zlib OR Apache-2.0 |
| `qr_code` | `=2.0.0` | Offline descriptor QR encoding. The existing camera scanner only decodes QR codes. | MIT OR Apache-2.0 |
| `async-hwi` | `=0.0.35` | Public account keys from a Ledger, BitBox02 or COLDCARD over USB HID. Neither the existing code nor the standard library speaks these device protocols. The features with an HTTP client or serial ports stay off. | BSD-3-Clause |
| `serialport` | `=4.10.1`, default features off (no libudev) | The USB serial port Jade and Specter DIY speak on. The standard library cannot find or configure one on the three systems. Used unmodified; the app ships its notice with the source link. | MPL-2.0 |
| `nusb` | `=0.2.10` | The vendor USB interface of a Trezor, which HIDAPI cannot open. Pure Rust, chosen over `trezor-client`, which links the LGPL library libusb and a protobuf runtime. | Apache-2.0 OR MIT |
| `bitcoin` / `tokio` | `0.32` / `1` | Account paths and keys for these reads, and the runtime the device library needs. Both were already used by the backend. | CC0-1.0 / MIT |
| `objc2` / `objc2-foundation` / `block2` / `dispatch2` / `core-foundation` / `security-framework` | macOS only | Touch ID, Keychain access control and the QR scanner's camera queue | MIT / Zlib OR Apache-2.0 OR MIT / MIT OR Apache-2.0 |

Across macOS arm64, Linux x86-64 and arm64, and Windows x86-64, the shipped
desktop uses 356 third-party packages including build dependencies.

| License expression | Packages |
| --- | ---: |
| MIT OR Apache-2.0 | 152 |
| MIT | 91 |
| Apache-2.0 OR MIT | 51 |
| CC0-1.0 | 15 |
| Apache-2.0 | 12 |
| BSD-3-Clause | 5 |
| Unlicense OR MIT | 4 |
| Zlib OR Apache-2.0 OR MIT | 4 |
| Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | 3 |
| BSD-2-Clause OR MIT OR Apache-2.0 | 2 |
| MIT OR Zlib OR Apache-2.0 | 2 |
| Unlicense | 2 |
| 0BSD OR MIT OR Apache-2.0 | 1 |
| BSD-2-Clause | 1 |
| MITNFA | 1 |
| BlueOak-1.0.0 | 1 |
| MIT OR Apache-2.0 OR Zlib | 1 |
| MIT AND Apache-2.0 | 1 |
| MIT AND BSD-3-Clause | 1 |
| MIT AND OFL-1.1 | 1 |
| MPL-2.0 | 1 |
| MIT OR GPL-3.0-only | 1 |
| (MIT OR Apache-2.0) AND Unicode-3.0 | 1 |
| BSD-2-Clause OR Apache-2.0 OR MIT | 1 |
| Zlib | 1 |

`serialport` is the one copyleft package compiled into the desktop app. The
MPL-2.0 covers its own files only, which are unmodified. No GPL or LGPL package is. `unescaper`, which
`serialport` needs on Linux, is used under its MIT option. `r-efi` (UEFI targets only, offered
under MIT OR Apache-2.0 OR LGPL-2.1-or-later) is listed but never built; should
it ever be, it is used under MIT OR Apache-2.0.

<details>
<summary>Third-party packages for the shipped targets (356, from <code>cargo tree --no-default-features --edges normal,build</code> and <code>cargo metadata</code> per target)</summary>

| Package | Version | License | Source |
| --- | --- | --- | --- |
| `adler2` | 2.0.1 | 0BSD OR MIT OR Apache-2.0 | crates.io |
| `aead` | 0.5.2 | MIT OR Apache-2.0 | crates.io |
| `aes` | 0.8.4 | MIT OR Apache-2.0 | crates.io |
| `aes` | 0.9.4 | MIT OR Apache-2.0 | crates.io |
| `aes-gcm` | 0.10.3 | Apache-2.0 OR MIT | crates.io |
| `aho-corasick` | 1.1.5 | Unlicense OR MIT | crates.io |
| `anyhow` | 1.0.105 | MIT OR Apache-2.0 | crates.io |
| `apple-native-keyring-store` | 1.0.2 | MIT OR Apache-2.0 | crates.io |
| `arrayref` | 0.3.9 | BSD-2-Clause | crates.io |
| `arrayvec` | 0.7.8 | MIT OR Apache-2.0 | crates.io |
| `async-broadcast` | 0.7.2 | MIT OR Apache-2.0 | crates.io |
| `async-channel` | 2.5.0 | Apache-2.0 OR MIT | crates.io |
| `async-executor` | 1.14.1 | Apache-2.0 OR MIT | crates.io |
| `async-hwi` | 0.0.35 | BSD-3-Clause | crates.io |
| `async-io` | 2.6.0 | Apache-2.0 OR MIT | crates.io |
| `async-lock` | 3.5.0 | Apache-2.0 OR MIT | crates.io |
| `async-process` | 2.5.0 | Apache-2.0 OR MIT | crates.io |
| `async-recursion` | 1.2.0 | MIT OR Apache-2.0 | crates.io |
| `async-signal` | 0.2.14 | Apache-2.0 OR MIT | crates.io |
| `async-task` | 4.7.1 | Apache-2.0 OR MIT | crates.io |
| `async-trait` | 0.1.92 | MIT OR Apache-2.0 | crates.io |
| `atomic-waker` | 1.1.2 | Apache-2.0 OR MIT | crates.io |
| `autocfg` | 1.5.1 | Apache-2.0 OR MIT | crates.io |
| `base16ct` | 0.2.0 | Apache-2.0 OR MIT | crates.io |
| `base32` | 0.4.0 | MIT OR Apache-2.0 | crates.io |
| `base58` | 0.2.0 | MIT | crates.io |
| `base58ck` | 0.1.101 | CC0-1.0 | crates.io |
| `base64` | 0.21.7 | MIT OR Apache-2.0 | crates.io |
| `base64` | 0.22.1 | MIT OR Apache-2.0 | crates.io |
| `base64ct` | 1.8.3 | Apache-2.0 OR MIT | crates.io |
| `bech32` | 0.11.1 | MIT | crates.io |
| `bitbox-api` | 0.9.0 | Apache-2.0 | crates.io |
| `bitcoin` | 0.32.102 | CC0-1.0 | crates.io |
| `bitcoin-consensus-encoding` | 1.3.0 | CC0-1.0 | crates.io |
| `bitcoin-internals` | 0.6.0 | CC0-1.0 | crates.io |
| `bitcoin-internals` | 0.7.0 | CC0-1.0 | crates.io |
| `bitcoin-io` | 0.1.101 | CC0-1.0 | crates.io |
| `bitcoin-units` | 0.1.102 | CC0-1.0 | crates.io |
| `bitcoin_hashes` | 0.13.1 | CC0-1.0 | crates.io |
| `bitcoin_hashes` | 0.14.101 | CC0-1.0 | crates.io |
| `bitcoin_hashes` | 1.2.0 | CC0-1.0 | crates.io |
| `bitflags` | 1.3.2 | MIT OR Apache-2.0 | crates.io |
| `bitflags` | 2.13.2 | MIT OR Apache-2.0 | crates.io |
| `blake2` | 0.10.6 | MIT OR Apache-2.0 | crates.io |
| `block-buffer` | 0.10.4 | MIT OR Apache-2.0 | crates.io |
| `block-buffer` | 0.12.1 | MIT OR Apache-2.0 | crates.io |
| `block-padding` | 0.4.2 | MIT OR Apache-2.0 | crates.io |
| `block2` | 0.6.2 | MIT | crates.io |
| `blocking` | 1.7.0 | Apache-2.0 OR MIT | crates.io |
| `bumpalo` | 3.20.4 | MIT OR Apache-2.0 | crates.io |
| `bytemuck` | 1.25.2 | Zlib OR Apache-2.0 OR MIT | crates.io |
| `bytemuck_derive` | 1.12.1 | Zlib OR Apache-2.0 OR MIT | crates.io |
| `byteorder` | 1.5.0 | Unlicense OR MIT | crates.io |
| `bytes` | 1.12.1 | MIT | crates.io |
| `cbc` | 0.2.1 | MIT OR Apache-2.0 | crates.io |
| `cc` | 1.11.2 | MIT OR Apache-2.0 | crates.io |
| `cfg-if` | 1.0.5 | MIT OR Apache-2.0 | crates.io |
| `cfg_aliases` | 0.2.2 | MIT | crates.io |
| `chacha20` | 0.9.1 | Apache-2.0 OR MIT | crates.io |
| `chacha20poly1305` | 0.10.1 | Apache-2.0 OR MIT | crates.io |
| `chrono` | 0.4.46 | MIT OR Apache-2.0 | crates.io |
| `cipher` | 0.4.4 | MIT OR Apache-2.0 | crates.io |
| `cipher` | 0.5.2 | MIT OR Apache-2.0 | crates.io |
| `cmov` | 0.5.4 | Apache-2.0 OR MIT | crates.io |
| `coldcard` | 0.13.0 | MIT | crates.io |
| `concurrent-queue` | 2.5.0 | Apache-2.0 OR MIT | crates.io |
| `const-oid` | 0.10.3 | Apache-2.0 OR MIT | crates.io |
| `const-oid` | 0.9.6 | Apache-2.0 OR MIT | crates.io |
| `core-foundation` | 0.10.1 | MIT OR Apache-2.0 | crates.io |
| `core-foundation-sys` | 0.8.7 | MIT OR Apache-2.0 | crates.io |
| `cpubits` | 0.1.1 | MIT OR Apache-2.0 | crates.io |
| `cpufeatures` | 0.2.17 | MIT OR Apache-2.0 | crates.io |
| `cpufeatures` | 0.3.1 | MIT OR Apache-2.0 | crates.io |
| `crc` | 3.4.0 | MIT OR Apache-2.0 | crates.io |
| `crc-catalog` | 2.5.0 | MIT OR Apache-2.0 | crates.io |
| `crc32fast` | 1.5.6 | MIT OR Apache-2.0 | crates.io |
| `crossbeam-utils` | 0.8.23 | MIT OR Apache-2.0 | crates.io |
| `crypto-bigint` | 0.5.5 | Apache-2.0 OR MIT | crates.io |
| `crypto-common` | 0.1.7 | MIT OR Apache-2.0 | crates.io |
| `crypto-common` | 0.2.2 | MIT OR Apache-2.0 | crates.io |
| `csv-core` | 0.1.13 | Unlicense OR MIT | crates.io |
| `ctr` | 0.9.2 | MIT OR Apache-2.0 | crates.io |
| `ctutils` | 0.4.8 | Apache-2.0 OR MIT | crates.io |
| `curve25519-dalek` | 4.1.3 | BSD-3-Clause | crates.io |
| `curve25519-dalek-derive` | 0.1.1 | MIT OR Apache-2.0 | crates.io |
| `der` | 0.7.10 | Apache-2.0 OR MIT | crates.io |
| `digest` | 0.10.7 | MIT OR Apache-2.0 | crates.io |
| `digest` | 0.11.3 | MIT OR Apache-2.0 | crates.io |
| `dispatch2` | 0.3.1 | Zlib OR Apache-2.0 OR MIT | crates.io |
| `doc-comment` | 0.3.4 | MIT | crates.io |
| `ecdsa` | 0.16.9 | Apache-2.0 OR MIT | crates.io |
| `ed25519` | 2.2.3 | Apache-2.0 OR MIT | crates.io |
| `ed25519-dalek` | 2.2.0 | BSD-3-Clause | crates.io |
| `either` | 1.19.0 | MIT OR Apache-2.0 | crates.io |
| `elliptic-curve` | 0.13.8 | Apache-2.0 OR MIT | crates.io |
| `endi` | 1.1.1 | MIT | crates.io |
| `enumflags2` | 0.7.12 | MIT OR Apache-2.0 | crates.io |
| `enumflags2_derive` | 0.7.12 | MIT OR Apache-2.0 | crates.io |
| `equivalent` | 1.0.3 | Apache-2.0 OR MIT | crates.io |
| `errno` | 0.3.15 | MIT OR Apache-2.0 | crates.io |
| `event-listener` | 5.4.2 | Apache-2.0 OR MIT | crates.io |
| `event-listener-strategy` | 0.5.4 | Apache-2.0 OR MIT | crates.io |
| `fastrand` | 2.5.0 | Apache-2.0 OR MIT | crates.io |
| `fdeflate` | 0.3.7 | MIT OR Apache-2.0 | crates.io |
| `ff` | 0.13.1 | MIT OR Apache-2.0 | crates.io |
| `find-msvc-tools` | 0.1.15 | MIT OR Apache-2.0 | crates.io |
| `fixedbitset` | 0.4.2 | MIT OR Apache-2.0 | crates.io |
| `flate2` | 1.1.11 | MIT OR Apache-2.0 | crates.io |
| `futures` | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| `futures-channel` | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| `futures-core` | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| `futures-executor` | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| `futures-io` | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| `futures-lite` | 2.6.1 | Apache-2.0 OR MIT | crates.io |
| `futures-macro` | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| `futures-sink` | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| `futures-task` | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| `futures-util` | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| `generic-array` | 0.14.7 | MIT | crates.io |
| `getrandom` | 0.2.17 | MIT OR Apache-2.0 | crates.io |
| `getrandom` | 0.4.3 | MIT OR Apache-2.0 | crates.io |
| `ghash` | 0.5.1 | Apache-2.0 OR MIT | crates.io |
| `group` | 0.13.0 | MIT OR Apache-2.0 | crates.io |
| `hashbrown` | 0.17.1 | MIT OR Apache-2.0 | crates.io |
| `heck` | 0.4.1 | MIT OR Apache-2.0 | crates.io |
| `hex` | 0.4.3 | MIT OR Apache-2.0 | crates.io |
| `hex-conservative` | 0.1.2 | CC0-1.0 | crates.io |
| `hex-conservative` | 0.2.3 | CC0-1.0 | crates.io |
| `hex_lit` | 0.1.1 | MITNFA | crates.io |
| `hidapi` | 2.6.7 | MIT | crates.io |
| `hkdf` | 0.13.0 | MIT OR Apache-2.0 | crates.io |
| `hmac` | 0.12.1 | MIT OR Apache-2.0 | crates.io |
| `hmac` | 0.13.0 | MIT OR Apache-2.0 | crates.io |
| `home` | 0.5.12 | MIT OR Apache-2.0 | crates.io |
| `hybrid-array` | 0.4.15 | MIT OR Apache-2.0 | crates.io |
| `iana-time-zone` | 0.1.65 | MIT OR Apache-2.0 | crates.io |
| `indexmap` | 2.14.2 | Apache-2.0 OR MIT | crates.io |
| `inout` | 0.1.4 | MIT OR Apache-2.0 | crates.io |
| `inout` | 0.2.6 | MIT OR Apache-2.0 | crates.io |
| `io-kit-sys` | 0.4.1 | MIT OR Apache-2.0 | crates.io |
| `io-kit-sys` | 0.5.0 | MIT OR Apache-2.0 | crates.io |
| `itertools` | 0.10.5 | MIT OR Apache-2.0 | crates.io |
| `itertools` | 0.14.0 | MIT OR Apache-2.0 | crates.io |
| `itoa` | 1.0.19 | MIT OR Apache-2.0 | crates.io |
| `k256` | 0.13.4 | Apache-2.0 OR MIT | crates.io |
| `keyring-core` | 1.0.1 | MIT OR Apache-2.0 | crates.io |
| `lazy_static` | 1.5.1 | MIT OR Apache-2.0 | crates.io |
| `ledger-apdu` | 0.10.0 | Apache-2.0 | crates.io |
| `ledger-transport` | 0.10.0 | Apache-2.0 | crates.io |
| `ledger-transport-hidapi` | 0.10.0 | Apache-2.0 | crates.io |
| `ledger_bitcoin_client` | 0.6.2 | Apache-2.0 | crates.io |
| `libc` | 0.2.191 | MIT OR Apache-2.0 | crates.io |
| `linux-raw-sys` | 0.12.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | crates.io |
| `log` | 0.4.35 | MIT OR Apache-2.0 | crates.io |
| `mach2` | 0.4.3 | BSD-2-Clause OR MIT OR Apache-2.0 | crates.io |
| `mach2` | 0.5.0 | BSD-2-Clause OR MIT OR Apache-2.0 | crates.io |
| `memchr` | 2.8.3 | Unlicense OR MIT | crates.io |
| `minicbor` | 2.3.1 | BlueOak-1.0.0 | crates.io |
| `miniscript` | 12.3.8 | CC0-1.0 | crates.io |
| `miniz_oxide` | 0.8.9 | MIT OR Zlib OR Apache-2.0 | crates.io |
| `miniz_oxide` | 0.9.1 | MIT OR Zlib OR Apache-2.0 | crates.io |
| `mio` | 1.2.5 | MIT | crates.io |
| `multimap` | 0.8.3 | MIT OR Apache-2.0 | crates.io |
| `nix` | 0.26.4 | MIT | crates.io |
| `nix` | 0.30.1 | MIT | crates.io |
| `nix` | 0.31.4 | MIT | crates.io |
| `no-std-compat` | 0.4.1 | MIT | crates.io |
| `noise-protocol` | 0.2.1 | Unlicense | crates.io |
| `noise-rust-crypto` | 0.6.2 | Unlicense | crates.io |
| `num` | 0.4.3 | MIT OR Apache-2.0 | crates.io |
| `num-bigint` | 0.4.8 | MIT OR Apache-2.0 | crates.io |
| `num-complex` | 0.4.6 | MIT OR Apache-2.0 | crates.io |
| `num-derive` | 0.4.2 | MIT OR Apache-2.0 | crates.io |
| `num-integer` | 0.1.47 | MIT OR Apache-2.0 | crates.io |
| `num-iter` | 0.1.46 | MIT OR Apache-2.0 | crates.io |
| `num-rational` | 0.4.2 | MIT OR Apache-2.0 | crates.io |
| `num-traits` | 0.2.19 | MIT OR Apache-2.0 | crates.io |
| `nusb` | 0.2.10 | Apache-2.0 OR MIT | crates.io |
| `objc2` | 0.6.5 | MIT | crates.io |
| `objc2-core-foundation` | 0.3.2 | Zlib OR Apache-2.0 OR MIT | crates.io |
| `objc2-encode` | 4.1.0 | MIT | crates.io |
| `objc2-foundation` | 0.3.2 | MIT | crates.io |
| `once_cell` | 1.21.4 | MIT OR Apache-2.0 | crates.io |
| `opaque-debug` | 0.3.1 | MIT OR Apache-2.0 | crates.io |
| `ordered-stream` | 0.2.0 | MIT OR Apache-2.0 | crates.io |
| `parking` | 2.2.1 | Apache-2.0 OR MIT | crates.io |
| `pem-rfc7468` | 0.7.0 | Apache-2.0 OR MIT | crates.io |
| `petgraph` | 0.6.5 | MIT OR Apache-2.0 | crates.io |
| `pin-project-lite` | 0.2.17 | Apache-2.0 OR MIT | crates.io |
| `piper` | 0.2.5 | MIT OR Apache-2.0 | crates.io |
| `pkcs8` | 0.10.2 | Apache-2.0 OR MIT | crates.io |
| `pkg-config` | 0.3.34 | MIT OR Apache-2.0 | crates.io |
| `png` | 0.18.1 | MIT OR Apache-2.0 | crates.io |
| `polling` | 3.11.0 | Apache-2.0 OR MIT | crates.io |
| `poly1305` | 0.8.0 | Apache-2.0 OR MIT | crates.io |
| `polyval` | 0.6.2 | Apache-2.0 OR MIT | crates.io |
| `ppv-lite86` | 0.2.21 | MIT OR Apache-2.0 | crates.io |
| `prettyplease` | 0.1.25 | MIT OR Apache-2.0 | crates.io |
| `proc-macro-crate` | 3.5.0 | MIT OR Apache-2.0 | crates.io |
| `proc-macro2` | 1.0.107 | MIT OR Apache-2.0 | crates.io |
| `procwatch` | 0.1.0 | MIT | git (Rune) |
| `prost` | 0.11.9 | Apache-2.0 | crates.io |
| `prost` | 0.13.5 | Apache-2.0 | crates.io |
| `prost-build` | 0.11.9 | Apache-2.0 | crates.io |
| `prost-derive` | 0.11.9 | Apache-2.0 | crates.io |
| `prost-derive` | 0.13.5 | Apache-2.0 | crates.io |
| `prost-types` | 0.11.9 | Apache-2.0 | crates.io |
| `qr_code` | 2.0.0 | MIT OR Apache-2.0 | crates.io |
| `quircs` | 0.10.3 | MIT | crates.io |
| `quote` | 1.0.47 | MIT OR Apache-2.0 | crates.io |
| `rand` | 0.8.8 | MIT OR Apache-2.0 | crates.io |
| `rand_chacha` | 0.3.1 | MIT OR Apache-2.0 | crates.io |
| `rand_core` | 0.10.1 | MIT OR Apache-2.0 | crates.io |
| `rand_core` | 0.6.4 | MIT OR Apache-2.0 | crates.io |
| `rand_xoshiro` | 0.8.2 | MIT OR Apache-2.0 | crates.io |
| `raw-window-handle` | 0.6.2 | MIT OR Apache-2.0 OR Zlib | crates.io |
| `regex` | 1.13.1 | MIT OR Apache-2.0 | crates.io |
| `regex-automata` | 0.4.18 | MIT OR Apache-2.0 | crates.io |
| `regex-syntax` | 0.8.11 | MIT OR Apache-2.0 | crates.io |
| `rfc6979` | 0.4.0 | Apache-2.0 OR MIT | crates.io |
| `roxmltree` | 0.21.2 | MIT OR Apache-2.0 | crates.io |
| `rune` | 0.0.1 | MIT | git (Rune) |
| `rune-a11y` | 0.0.1 | MIT | git (Rune) |
| `rune-alloc` | 0.1.0 | MIT | git (Rune) |
| `rune-codecs` | 0.1.0 | MIT | git (Rune) |
| `rune-core` | 0.0.1 | MIT | git (Rune) |
| `rune-cpu-boot` | 0.0.1 | MIT | git (Rune) |
| `rune-dbus` | 0.0.1 | MIT | git (Rune) |
| `rune-deflate` | 0.1.0 | MIT | git (Rune) |
| `rune-devtools` | 0.0.1 | MIT | git (Rune) |
| `rune-edit` | 0.0.1 | MIT | git (Rune) |
| `rune-el` | 0.0.1 | MIT | git (Rune) |
| `rune-font` | 0.1.0 | MIT | git (Rune) |
| `rune-gpu` | 0.0.1 | MIT | git (Rune) |
| `rune-headless` | 0.0.1 | MIT | git (Rune) |
| `rune-highlights` | 0.0.1 | MIT AND Apache-2.0 | git (Rune) |
| `rune-host` | 0.0.1 | MIT | git (Rune) |
| `rune-image` | 0.0.1 | MIT | git (Rune) |
| `rune-jpeg` | 0.1.0 | MIT | git (Rune) |
| `rune-justify` | 0.1.0 | MIT | git (Rune) |
| `rune-kit` | 0.0.1 | MIT | git (Rune) |
| `rune-kit-core` | 0.0.1 | MIT | git (Rune) |
| `rune-layout` | 0.0.1 | MIT | git (Rune) |
| `rune-markdown` | 0.1.0 | MIT | git (Rune) |
| `rune-media-surface` | 0.0.1 | MIT | git (Rune) |
| `rune-motion` | 0.1.0 | MIT | git (Rune) |
| `rune-notify` | 0.0.1 | MIT | git (Rune) |
| `rune-objc` | 0.1.0 | MIT | git (Rune) |
| `rune-paint` | 0.0.1 | MIT | git (Rune) |
| `rune-present` | 0.0.1 | MIT | git (Rune) |
| `rune-render-core` | 0.0.1 | MIT | git (Rune) |
| `rune-render-fx` | 0.0.1 | MIT | git (Rune) |
| `rune-runtime` | 0.0.1 | MIT | git (Rune) |
| `rune-runtime-a11y` | 0.0.1 | MIT | git (Rune) |
| `rune-runtime-paint` | 0.0.1 | MIT | git (Rune) |
| `rune-shape` | 0.0.1 | MIT | git (Rune) |
| `rune-shell` | 0.0.1 | MIT | git (Rune) |
| `rune-staging` | 0.0.1 | MIT | git (Rune) |
| `rune-svg` | 0.0.1 | MIT AND BSD-3-Clause | git (Rune) |
| `rune-text` | 0.0.1 | MIT | git (Rune) |
| `rune-text-fonts` | 0.0.1 | MIT AND OFL-1.1 | git (Rune) |
| `rune-text-raster` | 0.0.1 | MIT | git (Rune) |
| `rune-text-types` | 0.0.1 | MIT | git (Rune) |
| `rune-transfer` | 0.0.1 | MIT | git (Rune) |
| `rune-unicode` | 0.1.0 | MIT | git (Rune) |
| `rune-unix` | 0.1.0 | MIT | git (Rune) |
| `rune-vector` | 0.0.1 | MIT | git (Rune) |
| `rune-vk-ffi` | 0.0.1 | MIT | git (Rune) |
| `rune-wayland` | 0.0.1 | MIT | git (Rune) |
| `rune-webp` | 0.1.0 | MIT | git (Rune) |
| `rune-wgsl` | 0.0.1 | MIT | git (Rune) |
| `rune-wgsl-gpu` | 0.0.1 | MIT | git (Rune) |
| `rune-win-com` | 0.0.1 | MIT | git (Rune) |
| `rune-win32` | 0.1.0 | MIT | git (Rune) |
| `rune-window` | 0.0.1 | MIT | git (Rune) |
| `rune-x11` | 0.0.1 | MIT | git (Rune) |
| `rune-xkb` | 0.1.0 | MIT | git (Rune) |
| `rustc_version` | 0.4.1 | MIT OR Apache-2.0 | crates.io |
| `rustix` | 0.38.44 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | crates.io |
| `rustix` | 1.1.6 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | crates.io |
| `scopeguard` | 1.2.0 | MIT OR Apache-2.0 | crates.io |
| `sec1` | 0.7.3 | Apache-2.0 OR MIT | crates.io |
| `secp256k1` | 0.29.100 | CC0-1.0 | crates.io |
| `secp256k1-sys` | 0.10.1 | CC0-1.0 | crates.io |
| `secret-service` | 5.2.0 | MIT OR Apache-2.0 | crates.io |
| `security-framework` | 3.7.0 | MIT OR Apache-2.0 | crates.io |
| `security-framework-sys` | 2.17.0 | MIT OR Apache-2.0 | crates.io |
| `semver` | 1.0.28 | MIT OR Apache-2.0 | crates.io |
| `serde` | 1.0.229 | MIT OR Apache-2.0 | crates.io |
| `serde_core` | 1.0.229 | MIT OR Apache-2.0 | crates.io |
| `serde_derive` | 1.0.229 | MIT OR Apache-2.0 | crates.io |
| `serde_json` | 1.0.157 | MIT OR Apache-2.0 | crates.io |
| `serde_repr` | 0.1.21 | MIT OR Apache-2.0 | crates.io |
| `serialport` | 4.10.1 | MPL-2.0 | crates.io |
| `sha2` | 0.10.9 | MIT OR Apache-2.0 | crates.io |
| `sha2` | 0.11.1 | MIT OR Apache-2.0 | crates.io |
| `shlex` | 2.0.1 | MIT OR Apache-2.0 | crates.io |
| `signal-hook-registry` | 1.4.8 | MIT OR Apache-2.0 | crates.io |
| `signature` | 2.2.0 | Apache-2.0 OR MIT | crates.io |
| `simd-adler32` | 0.3.10 | MIT | crates.io |
| `slab` | 0.4.12 | MIT | crates.io |
| `snafu` | 0.7.5 | MIT OR Apache-2.0 | crates.io |
| `snafu-derive` | 0.7.5 | MIT OR Apache-2.0 | crates.io |
| `socket2` | 0.6.5 | MIT OR Apache-2.0 | crates.io |
| `spki` | 0.7.3 | Apache-2.0 OR MIT | crates.io |
| `ssh-cipher` | 0.2.0 | Apache-2.0 OR MIT | crates.io |
| `ssh-encoding` | 0.2.0 | Apache-2.0 OR MIT | crates.io |
| `ssh-key` | 0.6.7 | Apache-2.0 OR MIT | crates.io |
| `subtle` | 2.6.1 | BSD-3-Clause | crates.io |
| `syn` | 1.0.109 | MIT OR Apache-2.0 | crates.io |
| `syn` | 2.0.119 | MIT OR Apache-2.0 | crates.io |
| `syn` | 3.0.10 | MIT OR Apache-2.0 | crates.io |
| `tempfile` | 3.27.0 | MIT OR Apache-2.0 | crates.io |
| `thiserror` | 1.0.69 | MIT OR Apache-2.0 | crates.io |
| `thiserror` | 2.0.24 | MIT OR Apache-2.0 | crates.io |
| `thiserror-impl` | 1.0.69 | MIT OR Apache-2.0 | crates.io |
| `thiserror-impl` | 2.0.24 | MIT OR Apache-2.0 | crates.io |
| `tokio` | 1.54.1 | MIT | crates.io |
| `tokio-macros` | 2.7.2 | MIT | crates.io |
| `toml_datetime` | 1.1.3+spec-1.1.0 | MIT OR Apache-2.0 | crates.io |
| `toml_edit` | 0.25.19+spec-1.1.0 | MIT OR Apache-2.0 | crates.io |
| `toml_parser` | 1.1.5+spec-1.1.0 | MIT OR Apache-2.0 | crates.io |
| `tracing` | 0.1.44 | MIT | crates.io |
| `tracing-attributes` | 0.1.31 | MIT | crates.io |
| `tracing-core` | 0.1.36 | MIT | crates.io |
| `typed-path` | 0.13.0 | MIT OR Apache-2.0 | crates.io |
| `typenum` | 1.20.1 | MIT OR Apache-2.0 | crates.io |
| `unescaper` | 0.1.10 | MIT OR GPL-3.0-only | crates.io |
| `unicode-ident` | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | crates.io |
| `universal-hash` | 0.5.1 | MIT OR Apache-2.0 | crates.io |
| `ur` | 0.5.2 | MIT | crates.io |
| `uuid` | 1.29.2 | Apache-2.0 OR MIT | crates.io |
| `version_check` | 0.9.5 | MIT OR Apache-2.0 | crates.io |
| `which` | 4.4.2 | MIT | crates.io |
| `windows-link` | 0.2.1 | MIT OR Apache-2.0 | crates.io |
| `windows-native-keyring-store` | 1.1.0 | MIT OR Apache-2.0 | crates.io |
| `windows-sys` | 0.52.0 | MIT OR Apache-2.0 | crates.io |
| `windows-sys` | 0.61.2 | MIT OR Apache-2.0 | crates.io |
| `windows-targets` | 0.52.6 | MIT OR Apache-2.0 | crates.io |
| `windows_x86_64_msvc` | 0.52.6 | MIT OR Apache-2.0 | crates.io |
| `winnow` | 1.0.5 | MIT | crates.io |
| `x25519-dalek` | 2.0.1 | BSD-3-Clause | crates.io |
| `zbus` | 5.19.0 | MIT | crates.io |
| `zbus-secret-service-keyring-store` | 1.0.1 | MIT OR Apache-2.0 | crates.io |
| `zbus_macros` | 5.19.0 | MIT | crates.io |
| `zbus_names` | 4.3.5 | MIT | crates.io |
| `zcheapstr` | 1.2.0 | MIT | crates.io |
| `zerocopy` | 0.8.63 | BSD-2-Clause OR Apache-2.0 OR MIT | crates.io |
| `zeroize` | 1.9.1 | Apache-2.0 OR MIT | crates.io |
| `zeroize_derive` | 1.5.0 | Apache-2.0 OR MIT | crates.io |
| `zip` | 9.1.3 | MIT | crates.io |
| `zlib-rs` | 0.6.10 | Zlib | crates.io |
| `zmij` | 1.0.23 | MIT | crates.io |
| `zopfli` | 0.8.4 | Apache-2.0 | crates.io |
| `zvariant` | 5.15.1 | MIT | crates.io |
| `zvariant_derive` | 5.15.1 | MIT | crates.io |
| `zvariant_utils` | 4.2.0 | MIT | crates.io |

</details>

`crates/kassiber-desktop/packaging/licenses/inventory.sh` regenerates a per-host
inventory, with flags for git, unknown and copyleft entries, from local data only.

## Notable downstream license note

The npm packages of the TypeScript provider broker
([plan 23](docs/plan/23-rust-provider-broker.md)) and the earlier Tauri desktop
are gone; Kassiber ships no JavaScript dependencies. Device sync was removed on
2026-09-30 together with its `spake2`, `zeroconf` and `qrcode` dependencies.
The Cargo lockfiles remain the authoritative transitive inventory.

### Optional document tools (not bundled)

On Linux, document readers run through the system's
[Bubblewrap](https://github.com/containers/bubblewrap) (LGPL-2.0-or-later).
Local evidence inspection can also use system
[Tesseract](https://github.com/tesseract-ocr/tesseract) (Apache-2.0).

Document OCR import can invoke an already installed `pdfinfo`/`pdftoppm` from
[Poppler](https://poppler.freedesktop.org/) to render explicitly selected local
PDF pages. Poppler is GPL-licensed; consult the actual distributor's COPYING
files and upstream license terms before any future bundling. No native binary
is copied into Kassiber, and the import fails explicitly when the tools are
missing.

RP2's `pycountry` dependency (LGPL-2.1-only) no longer ships or installs:
RP2 left with the Python reference (plan 22).

## Bundled source data

Kassiber also bundles a small Bitcoin-only subset of Kraken offline history for
daily OHLCVT values used as local fallback pricing data.

| Data | Files | Role | License / redistribution status |
| --- | --- | --- | --- |
| Kraken BTC daily OHLCVT history | `crates/rates/data/kraken/btc_daily/*.csv` | Offline fallback rates for `BTC-EUR` and `BTC-USD` | Unknown / not specified in the local export; review before public release redistribution |
| Report fonts | `crates/pdf/fonts/*.ttf`, `crates/pdf/fonts/*.otf` | DM Sans 4.004 (googlefonts/dm-fonts) and JetBrains Mono 2.304 (JetBrains release), unmodified, with Liberation Sans as glyph fallback and Noto Sans JP 2.004 Regular (notofonts/noto-cjk release `Sans2.004`, the Japanese subset OTF) for kana and kanji, embedded in Rust PDF reports; source URLs, versions and SHA-256 in `crates/pdf/fonts/README.md` | SIL OFL 1.1 |

## Development and test infrastructure

The public BIP174/370 PSBT vectors (Ava Chow) and BIP78 Payjoin vectors
(Nicolas Dorier) under `tests/fixtures/chain_analysis/` retain their BSD-2-Clause
license and attribution in that directory's README. The partition solver is
implemented independently; no am-i-exposed/Dojo solver code or entity dataset
is vendored. Research/reference vectors do not supply runtime attribution data.

The regtest Docker harness can build a local Sparrow Frigate image for Silent
Payments protocol testing. It is not a Kassiber runtime dependency.

| Project | Files | Role | License |
| --- | --- | --- | --- |
| [Sparrow Frigate](https://github.com/sparrowwallet/frigate) | `dev/regtest/Dockerfile.frigate`, `dev/regtest/compose.bitcoin.yml` | Optional regtest Electrum server for BIP352 Silent Payments discovery | Apache-2.0 |
| [serde_yaml](https://github.com/dtolnay/serde-yaml) | `crates/repo-checks/Cargo.toml` (dev only), `0.9.34`, locked transitive of Typst | Parses the GitHub Actions workflows for the repository's action pin-policy test; not linked into any shipped binary | MIT OR Apache-2.0 |

## Adapted source code

Some code is adapted from other open-source projects rather than installed as
a dependency. Each adapted file names its origin in a header comment.

| Project | Files | Role | License |
| --- | --- | --- | --- |
| [T3 Code](https://github.com/pingdotgg/t3code) | Under `crates/kassiber-desktop/src/`: the model picker in `assistant/picker/` (`data.rs` ranked search, keys and provider initials; `view.rs` and `mod.rs` its layout, trait marks, docked reasoning column and composer controls), the composer's send/stop marks, action buttons and prompt recall in `assistant/composer.rs`, the tool-approval row in `assistant/thread/approval.rs`, the docked right panel in `assistant/panel.rs`, the Settings → Assistant provider rows in `settings/ai.rs` and the add-provider form in `settings/aiform.rs`, the setup wizard's frame, step track and option card in `onboarding/fields.rs`, the surfaces' frame in `reports/diag/surfaces.rs`, the sheet and Settings modal in `shell/mod.rs` and `settings/mod.rs`, and the light-theme colour tokens in `theme.rs`; each ports the earlier Tauri desktop's adapted component it cites | Provider/model picker layout, ranked model search, keyboard navigation, favorites, composer controls, composer action buttons, ArrowUp prompt recall, the inline tool-approval row, and the model picker's docked reasoning column, speed toggle and permission-mode menu (after T3 Code's pending-approval row, approval actions, runtime-mode select and `ComposerModelEffort.tsx`), the Settings → Assistant provider rows (row layout and the provider status vocabulary, after T3 Code's provider instance cards and `providerStatus.ts`), the setup wizard's layout (after T3 Code's welcome wizard, wizard step track and settings rows), the docked right panel with its tab strip, `+` menu, surface launcher and maximize control, surface toolbars, the diff-style change list and the log tail (after T3 Code's diff and terminal panels), a sheet on narrow windows (after T3 Code's `RightPanelTabs`, `PreviewPanelShell`, `PanelLayoutControls`, `RightPanelSheet` and sheet popup), Settings as a large modal over the page with a grouped category rail (after T3 Code's `AppRouteModal` and `SettingsSidebarNav`), the redesigned composer outline, sent-message surface, inline code and thin scrollbars, and the light theme's zinc palette (after T3 Code's default light theme). Copyright (c) 2026 T3 Tools Inc. | MIT |
| [Simple Icons](https://simpleicons.org) | The Ollama mark in `crates/kassiber-desktop/src/assistant/picker/brands.rs` | Brand mark for Ollama providers in the model picker; the mark itself remains Ollama's trademark | CC0-1.0 |
| [RP2](https://github.com/eprbell/rp2), through the [Kassiber-maintained fork](https://github.com/bitcoinaustria/rp2) | `tax-engine/core/src/austria.rs`, `swaps.rs`, and `pool.rs` | Rust translations of the fork's Austrian and moving-average plugins (`plugin/country/at.py`, `plugin/country/at_native_tax_engine.py`, `plugin/accounting_method/moving_average.py`, and `moving_average_at.py`, at the pinned `rp2` commit above): Austrian markers and regimes, swap pairing and the multi-asset runner, and the pool methods. Copyright 2026 bitcoinaustria | Apache-2.0 |
| [oMLX](https://github.com/jundot/omlx) | The oMLX mark in `crates/kassiber-desktop/src/assistant/picker/brands.rs` | Brand mark for oMLX providers in the model picker, from the project's own icon | Apache-2.0 |
| [Maple](https://github.com/MaplePrivacyLabs/Maple) | The Maple mark in `crates/kassiber-desktop/src/assistant/picker/brands.rs` | Brand mark for Maple providers in the assistant setup and model picker, from Maple Work's `maple-mark.svg`; the mark itself remains Maple's trademark. Copyright (c) 2026 Open Secret | MIT |

### T3 Code license

```text
MIT License

Copyright (c) 2026 T3 Tools Inc.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Ark, Arkade and Bark artwork

- [Ark protocol mark](https://second.tech/images/ark-logo.svg) from Second,
  bundled as `assets/logos/integrations/ark.svg`. The desktop renders the
  monochrome mark in white on dark surfaces. The mark belongs to its owner.
- [Arkade brand kit](https://arkadeos.com/arkade-brand-kit.zip) from Ark Labs,
  edition 1, November 2026. The original purple and white marks in
  `assets/logos/integrations/arkade-{purple,white}.svg` identify Arkade.
- [Second's Bark plugin mark](https://gitlab.com/ark-bitcoin/bark-btcpay/-/blob/3afb4258b100791e61c1b57afd6ec4a43e597542/BTCPayServer.Plugins.Bark/Resources/img/bark.svg)
  from the BTCPay Server plugin, bundled as `assets/logos/integrations/bark.svg`.
  The [plugin license](https://gitlab.com/ark-bitcoin/bark-btcpay/-/blob/3afb4258b100791e61c1b57afd6ec4a43e597542/LICENSE)
  uses the MIT terms reproduced above with the following copyright notice.

  Copyright (c) 2026 The Bark Contributors

- The locally drawn USD₮ mark in `assets/logos/integrations/usdt.svg`
  identifies Tether's USDT in transaction flows.
- The [Peach favicon](https://peachbitcoin.com/img/favicon/favicon.svg) in
  `assets/logos/integrations/peach.svg` and the locally drawn lightning symbol
  in `assets/logos/integrations/boltz.svg` identify Peach and Boltz in Matches.

## Practical notes

- Third-party provider names and logos shown in the UI and reports are not covered by
  Kassiber's software license. They remain the property of their respective
  owners and are used solely for provider identification; their appearance
  does not imply endorsement, sponsorship, or affiliation.
- Preserve upstream notices and license texts when redistributing Kassiber with bundled third-party code.
- Treat bundled market-data redistribution status as release-blocking until the
  source terms are reviewed.
- If Kassiber adds another direct runtime dependency, add it here with short credit and license info.
- If a dependency introduces a notable licensing constraint, call that out here too.
- For a full release-time dependency inventory, prefer generated tooling or release artifacts over expanding this file by hand.

The Rust chain-client slice reuses the already listed `kassiber-net` transport,
`serde_json` protocol values, `base64` Core authentication, and `sha2` local
credential references. `tempfile` is test-only. It adds no upstream dependency,
license family, networking SDK or runtime installation requirement.

Bitcoin compatibility discovery reuses those internal chain/net clients and
the descriptor dependencies above. The shared clients preserve consent and
proxy policy that raw standard-library sockets would bypass. Only workspace
path dependencies change; no upstream package or license is added.

Bitcoin record composition also reuses the workspace's `kassiber-pydecimal`
for Python-compatible legacy BTC-valued graph fields and half-even satoshi
rounding. The standard library has no exact decimal arithmetic. This adds a
direct internal dependency only, with no new upstream package or license.
