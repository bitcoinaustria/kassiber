# Extension SDK v1

A Kassiber extension is a local WebAssembly file. Authors can parse exchange
exports and broker statements, model instruments, supply quotes, build custom
reports, maintain private application histories and produce arbitrary export
bytes. This repository ships the SDK and host. Build your application in
a separate project.
Extensions run on explicit CLI calls or from [native desktop pages](#native-desktop-pages).
They have no background jobs, network access, signing facilities, database
connection, desktop APIs or assistant access.

**Treat results as unreviewed third-party data.** A module can return convincing
but wrong numbers or repeat any input it receives. Check the publisher and
digest independently. Never build an untrusted source tree to try an extension.
Cargo build scripts and native tests run with your own privileges. Only the
compiled guest runs inside the WebAssembly interpreter.

## Ask an agent to build an extension

In the Assistant, try “Make me an extension that totals hours at a rate in
sats and flags unpaid invoices.” For an explicit local handoff, type
`/extension` followed by the requirements. Include the inputs, expected
output, rounding rules and one fictional example. Kassiber replies with a
prompt you can review and copy into Claude Code, Codex or another coding
agent. The interactive CLI chat also accepts `/extension`.

Without a book, provider or MCP setup, generate the same prompt in a terminal.

```sh
printf '%s\n' 'Build a form to split a bill in sats. Show any remainder separately.' |
  kassiber --format plain ext prompt --request -
```

Use `--request "…"` for a short public idea or stdin for multiline text.
`--machine` returns the Markdown in `data.prompt`. The [MCP server](mcp.md#extension-authoring)
exposes the same handoff as `build_extension`. If your agent only uses tools,
ask it to read the `extension-authoring` skill reference.

The [guide](../../crates/ai/skill_references/extension-authoring.md) tells
the agent how to scaffold a separate Rust project from a trusted checkout,
test it with synthetic data, compile it to Wasm and validate the package.
The agent needs its own development environment and permission to use it.
Kassiber generates instructions locally. It never gives that agent build,
install or approval privileges through the extension interface.

Use at most 4,096 UTF-8 bytes of plain text. Omit real names, keys, transaction
IDs and file paths. The prompt quotes your request and includes no additional
book data or conversation history. A filter catches some secrets and unsafe
formatting. Check the entire prompt before sharing it with another service.
Normal [chat history rules](ai.md#extension-authoring) still apply.

## Native desktop pages

Open **Settings → Extensions**. Drop one local `.wasm` file on the import
area or choose **Import extension**. Both routes inspect the same bytes
without running a handler. Kassiber warns about malicious extensions before
selection and again before opening.

Under **Create with AI**, copy the example bill-splitting request. The
Assistant version starts with `/extension`. The Claude or Codex version
includes the public English SDK guide. Edit your copy before sending it.
Neither button sends a message or copies any book data.

The package supplies its own ID, version and publisher. Anyone can claim a
familiar name. Compare the SHA-256 calculated by Kassiber with a digest from
an independent, trusted source. Check which data the desktop actions could
receive, including whether they can request fields across an entire history.
Choose **Cancel** if unsure. **Open despite risk** makes the controls available
for this session only. It grants no data access and runs no action. A package
with only CLI actions cannot be opened here.

Expand **Permissions and package details** to revisit the package hash and
possible disclosures, including exact history fields by action. No permanent
permission is saved. Check the current input before pressing **Run locally**.
For a file picker, only the selected bytes reach the guest. The filename
stays in the picker UI. Choose **End session** to discard the selection.

Packages are session-local. The desktop holds the exact bytes you inspected
and sends them with the displayed digest on every run. Picking another page
clears inputs and results. Leaving Extensions, clearing the session, locking
or activating privacy mode discards the screen state. A running worker may
finish after you leave. Its answer cannot populate a reopened page. Neither
operation installs a package, opens a book or saves a draft.

### Author a page

Add a `page` to an action in [extension.json](../../crates/extensions/template/extension.json).
Kassiber supplies navigation and execution controls. An action can use
`tables`, `portfolio` or both. Use `input: "none"` for a page without user
data, or `input: "file"` with no fields for a native file picker. With
fields, the host encodes their answers as a single UTF-8 JSON object on
the same file interface. For instance, a form action could declare these controls.

```json
{
  "name": "convert",
  "description": "Convert a Bitcoin amount to exact base units.",
  "input": "file",
  "outputs": ["tables"],
  "page": {
    "title": "Bitcoin units",
    "fields": [
      { "id": "label", "label": "Reference", "control": "text" },
      { "id": "amount", "label": "Amount", "control": { "decimal": { "scale": 11 } } },
      { "id": "unit", "label": "Unit", "control": { "choice": { "options": ["BTC", "sat"] } } },
      { "id": "out", "label": "Outgoing", "control": "toggle" }
    ]
  }
}
```

Use [`request.input.form()?`](../../crates/extension-sdk/src/ui.rs) in your
[handler](../../crates/extensions/template/lib.rs). Match `Answer::Text`
for text, decimals and choices, and `Answer::Toggle` for booleans. Use
`Input::from_form` in native tests. To reproduce a desktop request with
`ext test --action convert`, supply a file containing
`{"label":"Coffee","amount":"0.001","unit":"sat","out":true}`. Your handler
must still validate semantics,
including unit-dependent precision. The host checks both CLI and desktop
forms before invoking the handler.

- Provide at most 16 fields with unique IDs. Every field is required.
  Extra, missing or duplicate answers fail. Titles, labels and choice values
  are nonblank plain text up to 80 UTF-8 bytes. Text answers allow 256 bytes.
- Decimal strings use a dot and up to the declared scale (0–18). The SDK's
  exact `units` limits apply. Choices list 2–16 distinct strings. Toggles
  start off. There are no credential widgets, URL handlers or tool calls.
- The desktop accepts packages up to 512 KiB and inputs up to 192 KiB so
  both fit into one daemon message. A page may return up to 100 positions,
  8 tables, 8 columns per table and 512 cells in total including headers.
  Body cells allow 256 UTF-8 bytes. Oversized results fail as a whole.
- Labels and results are untrusted plain text. Never enter secrets. Wallet,
  history, artifact, append and crypto draft permissions are unavailable on
  pages. Use a separate CLI action for these.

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
routing. AI and MCP cannot select a module or pass a path. The desktop
page protocol accepts bytes only.

Remove one installed version with
`"$k" ext uninstall --directory "$dir" --sha256 "$pin"`. This checks the
hash before removing the file. It works even when the worker is unavailable
or the installed package uses an unsupported ABI. Saved outputs and user-imported transactions
remain independent. Use [import batch rollback](imports.md#import-runs-and-rolling-one-back)
for an actual import.

## Private application history

Use `ext preview` to run a journal action on a selected history. Pass
`--directory`, `--sha256`, `--state`, `--action` and `--passphrase-fd`.
The descriptor carries only the extension passphrase, separate from the
database unlock. A command may come from `--input FILE` or `--input -`
for stdin with a separate passphrase descriptor. Omit `--output` and
`--diagnostics-out` to avoid overwriting history. Both commands use stdout
only. Command files, decoded artifacts and captured stdout are plaintext.

For wallet and legacy journal actions declaring `artifact`, add `--allow-artifact`
to each invocation, including the preview and apply of an append. The host
rejects missing and unnecessary grants. This permits an opaque file in the
reply. It cannot certify what that file contains. Even a table-only action
could repeat every private field it received. Inspect outputs before sharing.

An action declaring `append` requires input. It can start a missing history.
Read the input, proposed result and existing event count. To proceed run
`ext apply` with the same arguments and `--approval` set to the preview's
`data.approval`. The host recomputes the SHA-256 approval digest over the
format, absolute destination, previous ciphertext digest, module identity,
request digest and preview. It reruns the module, rejects a mismatch, then
appends the approved command. A view without `append`
cannot commit. An applied response has `applied: true` and the new event
count. All results remain advisory for the core book.

The host encrypts the entire history with the backup service's age passphrase
format in memory. It stages ciphertext beside the destination, creates a new
file without clobbering, or locks an empty `.kassiber-history.lock` file,
rechecks the prior bytes and atomically replaces the old file. Use a private
local directory with reliable locking. Anyone who controls that directory
can delete or restore an older copy. An approval digest confirms the preview
contents, it does not authenticate a person or prevent rollback. Treat
hashes as sensitive. The first apply sets the passphrase. Keep it safe.

### Typed histories

For new stateful apps, add a top-level `records` schema. The same Wasm ABI
works with the [SDK types](../../crates/extension-sdk/src/records.rs).
Here is a minimal manifest for tracking a deposit and its corrections.

```json
{
  "api": 1, "id": "local.deposit", "version": "1", "publisher": "Local",
  "actions": [
    {"name":"deposit","input":"journal","description":"Record deposit","outputs":["append"]},
    {"name":"adjust","input":"journal","description":"Record correction","outputs":["append"]},
    {"name":"balance","input":"journal","description":"Review one deposit","outputs":["tables"]},
    {"name":"probe","input":"journal","description":"Check synthetic keys","outputs":["tables"]}
  ],
  "records": {
    "version": 1,
    "types": [
      {"action":"deposit","fields":[{"name":"key","kind":"id"},{"name":"amount","kind":"msat"},{"name":"memo","kind":"text"}]},
      {"action":"adjust","parent":"deposit","fields":[{"name":"key","kind":"id"},{"name":"amount","kind":"msat"}]}
    ],
    "reads": [
      {"action":"balance","fields":["deposit.amount","adjust.amount"]},
      {"action":"probe","all":true,"fields":["deposit.key","adjust.key"]}
    ]
  }
}
```

The host accepts only declared fields. All are required. Root records have a
unique `key`. A child repeats its parent's key, and the parent must already
exist. A type's optional `unique` list names additional ID fields, each
independently unique within the type. The host checks these across the archive
without granting the guest access to it. Names of types and fields use the
manifest identifier grammar without dots.

| Field kind | Wire value |
| --- | --- |
| `id` | 1–96 ASCII bytes. Start with a letter or digit, then use letters, digits, dots, underscores or hyphens. Invoice numbers and sale keys use this same grammar. |
| `text` | Nonblank plain text up to 1,024 bytes |
| `date` | Gregorian YYYY-MM-DD |
| `flag`, `count` | JSON boolean or unsigned 32-bit integer respectively |
| `msat` | Canonical signed integer string, up to 64 digits |
| `{"decimal":{"scale":2}}` | Exact signed decimal string with at most that many fractional digits, scale 0–18 |
| `{"rows":{"fields":[...]}}` | Up to 128 objects with required scalar fields. A grant shares the entire array. |

For a `deposit` input such as `{"key":"d1","amount":"5000","memo":"private"}`,
the worker gets only the new command. A `balance` request with input
`{"key":"d1"}` and `--grant selected:deposit.amount,adjust.amount` gets just
the amount fields of that deposit and its adjustments in commit order.
A projection shares the action names, order and number of the matching rows.
Unselected fields are absent. An append may request a selected projection
using the key in its command. A read with `"all":true` needs the exact
`all:` grant and receives the specified fields across the archive. A report's
optional command is the entire supplied file. Use the manifest's field order.
Each preview and apply needs its own grant. There are no standing permissions.

The CLI preserves literal extension timestamps in table and plain output.
For example, an `occurred_at` text field containing `1970-01-01T00:00:00Z`
keeps that value during review, erasure and recovery. Only book transactions
use that timestamp to indicate a missing time.

Typed journal actions can declare only `tables` and `append`. The host records
the validated command as canonical JSON and the authoring SHA-256. It shows
`proposed`, `destination`, `history_id` and `disclosed_records` separately from
the guest's `result`. The first approved append creates a random history ID.
Approval also binds the original input bytes and grant. The same checks run
in **Settings → Extensions**. Choose an action, create or open a history,
choose the JSON input, review the scope and enter the history passphrase in
Kassiber's masked field. Preview before approving. Never enter a passphrase in
an extension form. Closing the page discards the review but cannot cancel a
write already submitted. If you leave while a write is pending, reopen
**Settings → Extensions** in the original book to check its status and file
path. A pending write blocks another operation. Dismissing its final status
does not undo a change or remove an export. Check the original file before
retrying if the result is unknown. Status is kept only until dismissal or
application exit.

### Recovery, upgrades and sharing

In **Settings → Extensions → Manage history**, open a typed history without
loading a package. Choose invoice HTML, sale JSON, full recovery or erasure.
Select a new file for any export. Review the exact customer document or sale
as plain text. For an invoice, select an independently prepared
JSON file containing `due_msat` as an integer string and `payment_instructions`
as text (or null when nothing is due). Both must match the reviewed terms. Full recovery shows the schema,
record counts and SHA-256 of the entire plaintext file before you save it.
Desktop management reviews are limited to 512 KiB. If the records to erase
exceed 256 KiB, the desktop shows counts by action and a SHA-256 digest
of all affected records. The CLI shows every record. Either approval binds
the entire group. **End session** discards a pending review.

Copy the encrypted file to back it up. Restore to a new path and use
`kassiber --machine ext recover --state COPY --passphrase-fd 3` to validate
the copy without a guest. The JSON response on stdout contains the
**entire plaintext archive** in `data`. Keep it out of logs. The archive
format is `kassiber.extension.records.v2`. It includes the schema, current package,
history ID, predecessor hashes and ordered records with their original author.
After erasure, `erased` lists the one-based positions of missing records.
Each archive holds at most 100,000 lifetime slots, 32 MiB of logical JSON
and 96 MiB of storage JSON inside the age envelope. Before offering append
or copy approval the host counts erased slots and reserves space for the largest
possible encoding of each new key and nonce. Upgrade checks include the new
schema and predecessor metadata. The host validates the
whole archive in memory. A worker request still has a 3 MiB limit, so prefer
selected reads. Uninstall leaves the archive intact.

**Erasure is irreversible in the selected file.** Run
`ext erase --state FILE --record-key KEY --passphrase-fd 3` and inspect
`data.affected` in private. Repeat with `--approval` and the returned
`data.approval` to remove that root and all its children together. For example,
removing an invoice also removes every receipt and void under its key.
The daemon and CLI verify the source revision before replacing it. The
extension never runs. The preview itself contains plaintext.

The physical `kassiber.extension.records.v3` format uses a fresh random
XChaCha20-Poly1305 key per slot inside the authenticated age envelope.
Each slot authenticates the preceding digest. Erasure discards the selected
keys and preserves the ciphertext chain. Slot positions, lengths and count
remain visible to someone with the passphrase. Older typed v2 files convert
on the next approved write. Backups, previous versions, independent copies,
exports and filesystem remnants can still contain keys or plaintext.
This operation does not securely wipe a device or reverse a ledger handoff.
Uniqueness checks cover live records only. Never reuse an erased invoice
number or sale key. Check retention requirements before erasing records.

On desktop, import a candidate with a `probe` action, check its hash and
open it for this session. Choose **Upgrade history**. Select the original and a new destination.
Preview the schemas, choose **Check compatibility**, review the copy summary
and choose **Save encrypted copy**. For the CLI, install the candidate and run
`ext upgrade --directory DIR --sha256 NEW --state OLD --destination COPY --passphrase-fd 3`.
The reserved read action `probe` receives synthetic key-only events. It must
declare `all: true` and only `type.key` fields. It is unavailable for ordinary
reads. A successful probe demonstrates that the candidate accepts the fixture.
It cannot certify the guest's business rules.

1. Inspect both hashes, schemas and requested projections. To authorize the
   candidate for a separate copy, repeat with `--access` and the returned
   `data.access`. The host checks compatibility and displays a count and
   digest of the unchanged records. No real record reaches the candidate.
2. Check the diff. To create the copy, repeat with both `--access` and
   `--approval` using the second result's `data.approval`. The source revision
   and destination must still match. The new history uses the same passphrase,
   a fresh ID and the candidate pin. Future reads still require explicit grants.

An upgrade can reorder field declarations, including inside rows. Names,
types and decimal scales must still match.
The current upgrade path preserves existing fields, parents and uniqueness
constraints. It allows new record types, stricter uniqueness and changed
projections. Schema versions cannot decrease. Decline by stopping at either
preview. No staging files are created during review. Keep the original module
and archive for rollback. Changes made to separate copies do not synchronize.

For the [invoice](../../crates/commerce/src/invoice.rs) and
[sale](../../crates/commerce/src/lib.rs) contracts, `ext share`
renders one selected key entirely in the host. Review the exact final text
and destination before authorizing a new plaintext file. Guest-defined
artifacts and arbitrary document templates cannot enter this flow.

Preview with `kassiber --machine ext share --state FILE --record-key KEY --document invoice --destination NEW.html --passphrase-fd 3`.
Check `data.document` and independently verify the outstanding amount and
payment instructions against your own records. For the invoice export, repeat
the command with both `--approval` followed by the value of `data.approval`
and `--confirm-terms TERMS.json`. Enter the terms yourself in a private JSON
file. For example, a balance of 5000 msat with agreed instructions could use
`{"due_msat":"5000","payment_instructions":"Contact us privately to pay."}`.
The amount is a string and the instructions must match exactly. A paid or
voided invoice still requires a file with
`{"due_msat":"0","payment_instructions":null}`. For `--document sale`,
approve the preview with `--approval` alone. Omit the terms file on all previews.

### Legacy histories

Legacy append previews show the absolute destination and the exact proposed
event, including its base64 input bytes. Each encrypted file belongs to a single module hash. **Back up the history
and exact Wasm module together.** Neither book backups nor uninstall manage
these files. A rebuilt module can have a different hash and cannot open the
old history. For recovery with a trusted age implementation, the decrypted
UTF-8 JSON has `format: "kassiber.extension.history.v1"`, `package` (SHA-256)
and `events` (ordered action names and base64 data). Keep recovered plaintext
private. There is no automatic migration.

### Journal wire format

Declare `"input":"journal"` and include `"append"` in the outputs of
mutating actions only. The request input is
`{"journal":{"history":[{"action":"add","data":"MQ=="}],"command":"Mg=="}}`.
Typed histories contain the granted projection of earlier inputs. Legacy histories contain every approved input. The optional command is
base64 or null. Use `Journal::replay` with a deterministic validator, then
validate the proposed `journal.command(name)?` with the same function.
Return a normal SDK response or a fixed failure. A successful response for
an append action means the input is acceptable. No guest can supply a
replacement history. Test the same handler with `Event::new` and synthetic
history before compiling.

The host never forwards events to another guest by itself. There is no combined wallet and journal permission.

One command can supply 1 MiB. A serialized legacy history can contain up to 4,096
events and 2 MiB including base64 overhead. Interpreter fuel, memory,
request and reply budgets may bind earlier. Test real workloads and start
a fresh history before reaching the limits.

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
| `journal` | A typed projection or entire legacy history, plus an optional command |

| Output | Contract |
| --- | --- |
| `portfolio` | Up to 4,096 asset definitions and 10,000 signed movements. A quote is optional per asset |
| `tables` | Up to 32 tables with a title, 1–64 columns and up to 10,000 rectangular rows of plain strings each |
| `artifact` | A single standard base64 payload in `data.result.artifact`. The user chooses where to save it. Treat decoded files as untrusted |
| `crypto_draft` | Requires `file` and `portfolio`. Requests host-generated `data.transactions` for review |
| `append` | Requires `journal`. Allows the user to commit the exact input after a successful preview |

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

The tests use fixed-reply Wasm fixtures and cover desktop inspection and
execution, import deduplication, wallet grants, encrypted histories, recovery
and document delivery. CI also compiles and validates a newly scaffolded project.
