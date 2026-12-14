# Extension SDK v1

A Kassiber extension is a local WebAssembly file. Authors can parse exchange
exports and broker statements, model instruments, supply quotes, build custom
reports, and produce arbitrary export
bytes. This repository ships the SDK and host. Build your application in
a separate project.
Extensions run on explicit CLI calls.
This host rejects journal actions and record schemas. Their SDK types reserve the wire format for persistent storage.
They have no background jobs, network access, signing facilities, database
connection, desktop APIs or assistant access.

**Treat results as unreviewed third-party data.** A module can return convincing
but wrong numbers or repeat any input it receives. Check the publisher and
digest independently. Never build an untrusted source tree to try an extension.
Cargo build scripts and native tests run with your own privileges. Only the
compiled guest runs inside the WebAssembly interpreter.

## Install, run and remove

Set `k` to the Kassiber executable and `wasm` to your package file. Replace
action names and input paths below with those for your own package. Use a
private local directory separate from the book. This shell example uses
`jq` for JSON selection. For a third-party module, compare the hash from
`validate` to an independently obtained digest before installing.

```sh
dir="$HOME/kassiber-modules"
pin=$("$k" --machine ext validate --file "$wasm" | jq -er .data.sha256)
"$k" ext install --file "$wasm" --sha256 "$pin" --directory "$dir"
"$k" ext list --directory "$dir"
"$k" --machine ext run --directory "$dir" --sha256 "$pin" --action main
```

Installation creates `<sha256>.wasm` without executing code or overwriting
an existing file. The digest covers the exact module including its manifest.
`list` lists filenames, without loading modules. Use `ext validate --file
"$dir/$pin.wasm"` to inspect one. Every installed call checks the hash again
on the same bytes it executes. A digest identifies bytes, it cannot establish
publisher identity. There is no automatic trust, signature check, discovery,
download or update. Install a new hash alongside an old one and select the
old hash again to roll back. Each invocation grants access once.

Only `ext report` opens a book. It requires an installed package, an action
declaring `wallet`, explicit fields and all three selectors. On a disposable
[demo book](demo.md), set `root` to its returned `data_root` and run

```sh
"$k" --data-root "$root" --machine ext report --directory "$dir" --sha256 "$pin" \
  --action activity --fields asset,direction,excluded \
  --workspace "Regtest Demo" --profile "Regtest Demo" --wallet "Cold Storage"
```

The observation window accepts the same `--start` and `--end` filters as
`transactions list`. It refuses windows over 1,000 records to avoid silently
truncating a report. The host checks that `--fields` matches the action's
`wallet_fields` exactly, in any order, before requesting observations.
Only those fields reach the worker. An action with this grant sees asset, direction
and exclusion flag. It can infer row count and order. The selected records
include excluded and unconfirmed observations. They do not establish tax
facts or ownership. This read uses ordinary book unlock and broker read
authorization. File-only commands bypass book selection, migration and broker
routing. AI and MCP cannot select a module or pass a path.

Remove one installed version with
`"$k" ext uninstall --directory "$dir" --sha256 "$pin"`. This checks the
hash before removing the file. It works even when the worker is unavailable
or the installed package uses an unsupported ABI. Saved outputs and user-imported transactions
remain independent. Use [import batch rollback](imports.md#import-runs-and-rolling-one-back)
for an actual import.

For wallet actions declaring `artifact`, add `--allow-artifact` to each invocation.
Inspect all output before sharing it.

## Produce a crypto draft

For a package with a `transfers` action declaring `crypto_draft`, supply one
account’s fee-free deposits and withdrawals in the expected format. Inspect the complete result before extracting a generic JSON file.

```sh
"$k" --machine --output preview.json ext test --file "$wasm" --action transfers \
  --input "$input"
jq -e '.data.transactions' preview.json > reviewed.json
```

Verify every row against the original. Check the ticker identifies the same
asset in your book and check fees and direction. A malicious module can
misclassify an instrument. For a disposable book with a suitable wallet,
the separate write is `"$k" --data-root "$root" --machine wallets import-json
--workspace W --profile P --wallet WID --file reviewed.json`. Normal wallet
scope, duplicate checks, journal processing and price review apply. Other
crypto assets require [crypto scope](imports.md#assets-bitcoin-by-default-other-crypto-assets-by-choice).
Never feed stocks, trades, fee-bearing movements or swaps into this draft path.
The ordinary portfolio action keeps securities outside the book.

The host accepts only crypto-class instruments with unique supported tickers,
a single account, signed 64-bit magnitudes, positive `deposit` or negative
`withdrawal` movements. It creates unpriced generic observations and omits the
guest's event label, quote and all tax fields. The external ID is
`ext:<source-sha256>:<extension>:<account>:<movement>`. The source defaults to
the current package SHA-256, so unrelated packages cannot claim the same
source by copying a manifest ID. The description includes the current
extension ID, version, SHA-256 and instrument key. Only the explicit
import persists those rows. Preview files are ordinary plaintext exports.

**When upgrading**, compare the old and new drafts before importing. A
different build gets a separate source by default and can duplicate previous
imports. Verify that the provider and the manifest's extension ID are unchanged
and that the same account and movement IDs still identify the same observations.
Changing the extension ID changes the draft IDs even with the original digest.
The importer may then reject a previously imported row under its new ID.

Once verified, pass `--draft-source-sha256 ORIGINAL` to `ext run` or `ext test`
on every subsequent draft. Use the original package's lowercase digest, even
after several upgrades. An explicitly empty value is rejected. This option
affects only draft IDs. Kassiber cannot verify the relationship between builds.
Incorrect reuse can cause distinct movements to be treated as duplicates.

`ext run` checks the installed package against its current `--sha256` pin.
`ext test --file` validates the selected file without comparing it to a pin.

## Write an extension

From a trusted checkout, use the [pinned compiler](../../rust-toolchain.toml).
Only authors need the additional Rust target. The CLI embeds the interpreter.
Generate a fresh out-of-tree crate. The scaffold has a placeholder action
that rejects every request with `Unsupported` until you implement it.

```sh
rustup target add wasm32-unknown-unknown
cargo build --locked -p kassiber
k=target/debug/kassiber
"$k" ext new --directory ../hello-kassiber --sdk crates/extension-sdk
cargo test --manifest-path ../hello-kassiber/Cargo.toml
cargo build --manifest-path ../hello-kassiber/Cargo.toml --release --target wasm32-unknown-unknown
wasm=../hello-kassiber/target/wasm32-unknown-unknown/release/hello_kassiber.wasm
"$k" --machine ext validate --file "$wasm"
```

Edit `extension.json` and implement `fn handle(request: Request) -> Reply`.
The [SDK](../../crates/extension-sdk/src/lib.rs) supplies the public types,
`units` for exact decimal conversion, byte and artifact helpers, and
`extension!("../extension.json", handle)` for the ABI. Call the handler
directly in native tests with `Input::file(bytes)`, `Input::None`, or synthetic
`Input::Wallet` rows. Build in release mode and distribute the single Wasm
file plus its digest. Preserve the custom section when stripping symbols.

### SDK versions and portable projects

The manifest's `api` selects the wire contract. The host accepts API 1 and
rejects unknown versions. The manifest's `version` identifies your extension.
Cargo checks the exact Rust SDK version used by the scaffolding CLI.

`ext new` writes an absolute SDK path for local development. Before sharing
the source, put a trusted Kassiber checkout at a pinned Git revision inside
your project, for example as a submodule named `vendor/kassiber`. Keep the
generated version requirement and replace the absolute path in your
`Cargo.toml` with a path relative to that file.

```toml
[dependencies]
kassiber-extension-sdk = { path = "vendor/kassiber/crates/extension-sdk", version = "=1.0.0" }
```

Commit the checkout reference and your project's `Cargo.lock`. Verify
`cargo test --locked` in a fresh checkout with the submodule initialized.
The lockfile alone cannot pin the contents of a local path dependency.

The [manifest schema](../../crates/extension-sdk/manifest.schema.json) supports
editor validation. The host also enforces byte limits, unique action names
and semantic checks.
Use API 1, a stable globally distinctive ID, a version, a publisher and 1–64
actions. IDs, versions, names, movement IDs, event labels, keys, symbols and
account keys use 1–96 ASCII letters, digits, dots, underscores or hyphens
and start with a letter or digit. Display text excludes control characters
and directional overrides. Publisher and description limits are 128 and 512
UTF-8 bytes. Unknown fields or capabilities fail validation.

An action receives exactly one input scope and declares one or more outputs.
Wallet actions must declare a nonempty array of unique `wallet_fields`.
Choose from `occurred_at`, `asset`, `direction`, `amount_msat`, `fee_msat`
and `excluded`. Only wallet actions accept this property. Unrequested fields
are absent from the JSON and become `None` in the Rust SDK. Earlier development
wallet manifests without a field list must be updated and rebuilt. The host
refuses them instead of silently granting every field.

| Scope | Data |
| --- | --- |
| `none` | No user data, useful for templates and static references |
| `file` | Entire chosen file as standard padded base64, up to 2 MiB. No filename or other files |
| `wallet` | A single selected observation window, ordered oldest first |

| Output | Contract |
| --- | --- |
| `portfolio` | Up to 4,096 asset definitions and 10,000 signed movements. A quote is optional per asset |
| `tables` | Up to 32 tables with a title, 1–64 columns and up to 10,000 rectangular rows of plain strings each |
| `artifact` | A single standard base64 payload in `data.result.artifact`. The user chooses where to save it. Treat decoded files as untrusted |
| `crypto_draft` | Requires `file` and `portfolio`. Requests host-generated `data.transactions` for review |

Use a key such as a venue plus symbol, an ISIN or a chain plus contract.
Host position IDs are `ext:<extension>:<key>`. Symbols may coincide across
instruments. Classes are `crypto`, `stock`, `fund`, `bond`, `commodity`, `fiat`,
`derivative` and `other`. Crypto uses 11 decimals, including BTC msat. Other
instruments allow 0–18. Movements reference a declared key and carry a unique
ID per account, an event name, an RFC 3339 timestamp and canonical nonzero signed
integer units in a string, up to 64 digits. Quotes use a three-letter uppercase
currency, a positive decimal string with at most 18 fractional digits and an
RFC 3339 `as_of` at or after the last movement. Use one closing quote per
instrument. Sum and valuation arithmetic use arbitrary-size integers.

### Worker isolation

The host starts a fresh copy of the running Kassiber binary for each validation
and execution. It uses two anonymous pipes, no inherited user descriptors
and discarded stderr. The parent clears the environment. On Windows it
passes only system, profile, application data and temporary directory
variables for AppContainer startup. Wasm cannot read them. The worker
enters before book setup.
It receives module bytes and, for execution, the selected request. The host
checks the returned manifest, enforces permissions, validates results and
performs any approved writes. A worker failure or 15-second deadline aborts
the operation. Production has no in-process fallback.

On little-endian 64-bit Linux x86-64 and ARM64, the worker requires seccomp
and procfs. Before reading the module it disables core dumps, sets
`no_new_privs`, caps CPU time at 8 seconds and virtual address space at
768 MiB, and installs a system call allowlist. It can read stdin, write
stdout, manage non-executable anonymous memory and use a few runtime
primitives. File opens, sockets and child launches are denied. Unsupported
Linux architectures fail closed.

macOS requires a deny-by-default Seatbelt profile, an eight-second CPU limit
and zero core and file size limits. Windows launches a fresh AppContainer
with no capabilities and verifies the worker token. The parent creates a
uniquely named Windows profile before launch and requests deletion when it
releases the worker. A crash or cleanup failure can leave profile data on
disk. Subsequent runs never reuse that profile. A job limits the worker to one
process, 768 MiB and eight seconds of user CPU. Dynamic code and Win32k
calls are disabled. Windows can still expose files readable by all app
containers. An installation that denies launch to the container cannot
run extensions. Missing platform restrictions abort the operation.
Run the IPC isolation tests on the target OS before relying on a build.
The interpreter and host validation remain part of the security boundary.

### Language-neutral ABI

The host accepts core Wasm32 modules up to 4 MiB, no imports, no start function,
one exported `memory` and exactly one `kassiber.v1` custom section holding
the UTF-8 manifest (64 KiB maximum). It uses Wasmi's strict module limits.
Every invocation gets a fresh interpreter store, at most 32 MiB linear memory,
one table of at most 16,384 elements and 100 million fuel units. There is no
WASI, environment, clock, filesystem, socket or host function. Resource limits
can reject a large workload before its nominal input limit.

1. Export `kassiber_alloc(i32) -> i32`. The host calls it with the JSON byte
   count and copies the request to the returned unsigned offset (3 MiB maximum).
2. Export `kassiber_run() -> i64`. Read the request and return the unsigned
   response offset in the high 32 bits and byte count in the low 32 bits.
   Keep the buffer alive until the host copies it. The limit is 2 MiB.
3. Use UTF-8 JSON. For example, a file with bytes 0 and 255 arrives as
   `{"api":1,"action":"example","input":{"file":"AP8="}}`. Empty input scope
   uses `"none"`, wallet input uses `{"wallet":[...]}`. A reply can be
   `{"Ok":{"artifact":"AP8="}}` or `{"Err":"invalid_input"}`. Other errors
   are `unsupported`, `precision` and `overflow`. The host suppresses trap
   details and malformed guest replies. It adds the manifest, module hash,
   request hash and advisory flag to successful previews.

Run the host integration suite with a strict socket observer.

```sh
cargo test --locked -p kassiber --features test-harness --test extensions
```

The tests use fixed replies and cover worker isolation, wallet grants and import drafts.
CI also compiles and validates a newly scaffolded project.
