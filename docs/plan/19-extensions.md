# Extensions

Status 2026-12-13. The [Rust SDK and offline WebAssembly host](../reference/extensions.md)
implement CLI actions and native desktop pages. The contribution policy and removals below
remain in force. The earlier Python design is historical.

## Implemented Rust model

The `kassiber-extension-sdk` crate defines the guest contract, and
`kassiber-extensions` validates and runs packages in a dedicated worker
with a fresh Wasmi store. The parent checks manifests, enforces grants and
validates responses. The CLI supplies the selected file, module-bound history
or explicitly selected fields from the transaction reader. An explicit package hash and
command select an installed action once. No user code is linked into core.
The [example](../../extensions/portfolio/) builds against the public SDK.
The [Bitcoin business examples](../reference/bitcoin-business.md) exercise
approved appends, private history replay and an explicit, limited handoff.
Individual apps own their data models. The host owns encryption and storage.

Extension assets have namespaced keys and exact integer quantities. The
[book contract](24-crypto-assets.md) still applies. Stocks and other securities
stay in the preview. Only a separate generic import can write a reviewed crypto
draft. No extension changes custody, ownership, pricing authority or tax policy.

## Private business apps

The [typed history contract](../reference/extensions.md#typed-histories)
is available to SDK v1 guests. The host checks versioned records, exact
amounts, references and uniqueness before execution. CLI and desktop use the
same single-use field grants, preview and approval guard. The host assigns
each encrypted history a random identity and records the authoring hash
on each append. Legacy journals keep their original full-history reader.

The [invoice example](../reference/bitcoin-business.md) uses selected reads
for receipts and status, and a separate explicit all-records grant for aging.
Customer documents and bookkeeping handoffs run entirely in the host. A
module cannot provide invoice HTML, payment codes or external resources.
Only the user supplies terms and separately confirms them for export.
Business records remain separate from wallet, custody and tax facts.

The CLI and desktop support guest-free recovery and two-stage compatible upgrades.
Only synthetic keys reach the candidate during review. The host checks
the records itself, preserves original author hashes and creates a separate
copy after approval. Typed storage uses a separate encryption key per record.
Approved erasure drops the keys for a root and its children from the current
file while retaining the ciphertext chain. Older copies can still be read.
There are no field transformations, standing grants, managed snapshots,
network permissions or AI execution.

### Tests before relying on this for a business

- Vary unrelated customer and wallet data. The selected invoice's worker
  input and rendered bytes must stay identical. Verify that guest text
  cannot supply consent controls, external resources or a payment QR code.
- Give a different binary the same manifest ID. Verify it receives no real
  records before permission. Reject a migration, interrupt it, or change the
  source after preview. The original must remain readable and unchanged,
  with no new active history or inherited grants.
- Restore a backup without executing the original package. Inspect and
  export records, including their schema and provenance. Test recovery
  beyond v1's 4,096-event and 2 MiB limits and compare any incremental
  results with a complete replay. Document what remains in older backups
  after deleting customer data.
- Verify that the CLI and desktop agree on the exact event to append.
  Changing the command, package, history or destination invalidates approval.
  Neither appending nor exporting may change the core book.

The remainder records the original proposal and its rationale. The Rust API
reference supersedes the Python packaging, language, sandbox and lifecycle sketches.

## Direction

Kassiber will support extensions, including ones for use cases the project
does not pursue itself: other assets, stablecoins, other jurisdictions and
other platforms. Core stays Bitcoin-first. It ships Bitcoin and Liquid
support only, but its data model must represent another asset exactly when an
extension supplies one.

Extensions must not weaken the product guarantees: no egress before consent,
fail-closed custody, redacted agent projections, watch-only operation, and one
accounting decision shared by the CLI, desktop and AI.

## Historical baseline

Audit at `a5f8aa41`, rechecked against `cea200b8` for BTCPay, offline mode
and the transaction graph:

- There is no plugin loading, entry point or discovery. The removed
  ledger's jurisdiction loader explicitly refused plugin imports.
- Integration points are closed lists. Adding an exchange touches eight places
  ([add-exchange playbook](../../skills/kassiber/references/add-exchange.md)).
  A report is wired into the CLI `if` chain, the daemon kind allowlist and
  dispatch, `command_capabilities.py`, and AI/MCP tools. `daemon.py` has over
  300 `kind ==` branches. The Rust daemon-kind allowlist is compiled.
- The existing seams are the Lightning adapter registry
  (`core/lightning/registry.py`), the `ChainObserver` protocol,
  `POLICY_BUILDERS` in `tax_policy.py`, and RP2 country plugins. (The
  replication `ObjectTransport` protocol left with device sync.)
- BTC is hard-wired in units (`msat.py`), rate pairs (`BTC-USD`, `BTC-EUR`),
  and importers that skip or reject non-BTC rows. Custody quantity is already
  per asset.
- Austria is referenced about 790 times across 36 generic modules, including
  `transactions.at_*` and `journal_entries.at_*` columns.

## Feature split

### Core

- Wallet observation: BDK, LWK, Esplora, Electrum, Core RPC, silent payments.
- Ownership, custody, transfer and swap review, quarantine, custody gaps. This
  includes `privacy_hops`, `htlc_parser` and `source_overlap`, which custody
  and tax code import.
- RP2 with the generic policy, loan and channel roles, cost-basis pools,
  filed-report chain, BTC pricing.
- Portfolio, capital-gains, journal and summary reports; audit package;
  accountant-facing BTC subledger export.
- Generic column-mapped import and BIP-329 labels.
- BTCPay integration and commercial reconciliation, rebuilt in #626 around a
  shared core planner: read-only inspection, a setup plan per store payment
  method, then apply. The source registry and the extension setup flow reuse
  that inspect/plan/apply shape.
- The transaction graph in transaction detail, wallet coin views and
  post-sync graph filling (`transaction_graph.py`,
  `wallet_graph_references.py`). Only the investigation workbench moves out.
- SQLCipher, backup, proxy and no-egress, RAM logging, diagnostics, update
  check, release verification.
- Hosts that extensions contribute to: CLI, daemon, desktop shell, in-product
  AI, MCP, operator broker.

### Bundled extensions

Maintained in this repository and shipped with the app, but built only on the
extension API. Moving them out is how the API becomes real.

| Extension | Contents | Blocking coupling |
| --- | --- | --- |
| Lightning nodes | LND, CLN adapters, profitability report | none beyond the existing registry |
| Source of funds | case review, flow links, PDF/ZIP export | audit-package link projection; project export |
| Chain analysis and privacy | investigation workbench, datasets, watches, acquisition, PSBT and entropy analysis, Privacy Mirror, hygiene | index triggers installed on every database open (`db.py:3737`); `filed_report_chain` imports `chain_analysis.occurrences`; `reports.py:34` imports `privacy_linkage`; `privacy_hygiene` ↔ `chain_analysis.features` cycle |
| Platform importers | per-platform file parsers, Kraken/Coinbase/Binance APIs, Samourai file import | needs an importer registry; Whirlpool custody semantics stay core |
| Austria | E 1kv, Alt/Neu, KESt, Austrian PDF, exit-tax rules | inline `tax_country == "at"` branches and `at_*` columns |

Austria becomes the reference jurisdiction extension, enabled for Austrian
books by default. A second country has no seam until this move happens.

### Removed

- **General ledger (plans 17/18).** Remove from core rather than extract.
  Its domain package separates cleanly, but its selected-financial-context
  disclosure path runs through the daemon chat pipeline, which would make the
  hardest extension hook a v1 requirement. Keep the code on a tag; rebuild as
  an extension on the stable API if an organization needs it. The new
  [independent example](../../extensions/accounting/) implements balanced
  posting and reports without restoring the archived tables. The BTC
  subledger export stays core.

  Implemented 2026-09-30; the code is on git tag `archive/general-ledger`.
  New databases get no `gl_*` tables. Opening a database whose leftover
  tables are all empty drops the ledger's `external_documents` triggers and
  then the tables. Populated tables and their triggers stay intact
  (`core/legacy_ledger.py`); book deletion, reset, and partition fail closed
  with `legacy_ledger_present` until the user backs up and runs
  `kassiber maintenance purge-legacy-ledger --confirm`.
- **Device sync (plan 13).** Owner decision 2026-09-30. It spans every table,
  would require every extension to declare replication semantics, and carries
  five transports plus an unaudited SPAKE2 pairing implementation. Encrypted
  backup covers device moves. Users who want a synced copy can carry backup
  archives with a file-sync tool such as Syncthing. A live project directory
  must not be file-synced while any device has it open: SQLite and SQLCipher
  files with their WAL and conflict copies corrupt or fork.

  Implemented 2026-09-30: the code, CLI group, daemon kinds, desktop panel and
  sync-only dependencies are gone. Opening an older book drops its `sync_*`
  tables once and records a `device-sync-removal-v1` migration audit; authored
  rows keep their local values, and unused `transaction_edit_events.sync_*`
  columns stay in place.
- Small items: the NWC connection entry without an adapter, `saved_views`
  (one consumer), the AI-only swap-review context, and the unreachable
  pre-custody normalizer branches, which
  [plan 20](20-kassiber-tax-engine.md)'s phase 4 deleted.

## Extension model

### Tiers

1. **Data packs.** Declarative JSON: jurisdiction forms, chart packs, import
   column maps, asset definitions. No code; validated against a schema.
2. **Bundled extensions.** Python packages under `extensions/` in this
   repository, reviewed like core, loaded in-process, frozen into the app.
   First-party UI panels are compiled into the desktop at build time.
3. **Installed extensions.** Third-party code the user adds. Pure Python in
   v1, run by the app's bundled interpreter in a child process under an OS
   sandbox, speaking a versioned JSON-lines protocol over stdio. UI is
   declarative in v1: forms, tables and reports rendered by the host. No
   extension JavaScript runs in the webview, because it would inherit the
   Tauri bridge.

Tiers 2 and 3 use the same registration model, generated from one schema.
Only the transport differs.

A separate process alone contains nothing: it runs as the same user and can
still read the state root and open sockets. Tier 3 therefore depends on the
sandbox, which denies all network access and all filesystem access except the
extension's own read-only directory and a scratch directory. The only channel
is stdio to the host. The candidates are Seatbelt profiles on macOS, Landlock
plus seccomp on Linux, and an AppContainer or restricted token on Windows.
Where no sandbox is available, installed extensions do not run; there is no
unsandboxed fallback. WebAssembly is the portable alternative if per-platform
sandboxes prove too costly, at the price of a new runtime dependency.

### Permissions

Extensions may register importers, sources, assets, price sources, reports,
tax policies, CLI subcommands, daemon kinds under `ext.<id>.*`, and agent tools.
Bundled extensions may own tables prefixed `ext_<id>_`. Installed extensions
get a host-managed, namespaced store inside the encrypted book database and
never run SQL.

Extensions may not:

- change ownership, custody or transfer inference;
- write core tables directly (records enter through the import/review path and
  its quarantine);
- read descriptors, xpubs, secrets or wallet configuration;
- make network requests except through the host client, for manifest-declared
  destinations, after the user consents to that action;
- install triggers on core tables.

The manifest declares capabilities, egress destinations, tables, commands and
agent tools. Enabling an extension is an explicit user action; installing one
is not consent to any egress.

### v1 extension points

1. Importers: file parsers and column-map packs.
2. Assets and price sources.
3. Sources: API sync and account-style records, modelled on the Lightning
   registry.
4. Reports and exports that read journals.
5. Tax policies and jurisdiction packs.
6. Agent tools through the existing allowlist and consent machinery.

Custom custody interpreters are not an extension point.

## Installing an extension

Kassiber cannot vouch for third-party code. Core decides only what ships in
core and bundled extensions, and provides the SDK and host. The host limits
what an installed extension can reach and makes its effect on a book visible
and reversible. It cannot make a wrong importer correct.

### User flow

1. The user obtains an extension archive from its author, outside Kassiber:
   a release file, or a git URL at a pinned commit. There is no store.
2. **Settings → Extensions → Install from file** (CLI: `kassiber ext install`)
   verifies the archive hash and, when present, the author's signature, then
   shows the manifest: publisher, version, hash, capabilities, book-read
   scopes, network destinations, and a "not reviewed by Kassiber" label.
3. Installing is inert. It loads nothing and grants nothing.
4. Enabling is per book, never global. Before the first enable in a book, the
   host writes an encrypted backup snapshot of that book.
5. Extension functions appear where their core counterparts live (for example
   in the import dialog), labelled with the extension name.
6. An update is an explicit user action. The host shows a permission diff, and
   any new capability, scope or destination needs fresh approval. The previous
   version is kept for rollback.
7. Disabling or uninstalling offers two choices: keep the extension's records
   as ordinary provenance-tagged rows, or roll back its import batches. Either
   way, journals are rebuilt.

### No data loss

- Extensions never write core tables. Records they produce enter through the
  existing import path as import batches, with extension id and version as
  provenance. `core/import_batches.py` already plans and executes batch
  rollback without deleting data an import merely enriched.
- Records pass the same review and quarantine as any import. An extension
  cannot carry basis, establish ownership or finalize custody.
- Reports and exports record which extensions and versions contributed data,
  and readiness shows when a report depends on an installed extension.
- The pre-enable snapshot is the last resort, not the undo mechanism.

### No data leaks

- **Least data by default.** An importer receives only the file the user hands
  it and sees nothing from the book. Book reads require a declared, approved
  scope and use the same redacted projections as AI tools: no descriptors,
  xpubs, secrets or wallet configuration.
- **No network by default.** Requests go through the host client, only to
  manifest-declared destinations, only after the user consents to that
  action. They are recorded in the egress ledger and respect offline mode
  (#614) and `KASSIBER_NO_EGRESS`.
- **Host-held credentials.** API keys for an extension's service stay in the
  host's secret store. The host attaches them to requests to the declared
  destination, so the extension never reads them.
- **Untrusted output.** Text an extension returns is data. The Assistant does
  not treat it as instructions, and the renderer shows it without markup.
- **Diagnostics.** Extension stderr goes to the RAM log ring under the
  extension id and is redacted like core logs.

### Remaining risk

A sandboxed extension can still return plausible but wrong records. Review,
quarantine and report provenance make that visible; they do not prevent it.
Users who install a modified Kassiber build instead of an extension are outside
this model.

## Working in one repository

The repository stays one monorepo so an agent can change a contract and every
caller in one change. Boundaries are enforced by the quality gate, not by
splitting repositories.

```
kassiber/                 host and core
kassiber/extension_api/   the only module extensions import
extensions/
  AGENTS.md               scoped rules for extension work
  <id>/
    extension.toml        manifest
    pyproject.toml        uv workspace member
    kassiber_ext_<id>/    code
    ui/                   optional build-time panel (bundled only)
    tests/
templates/extension/      starter template, same shape as extensions/<id>
```

Gate checks:

- **Import boundary.** An AST test fails if `extensions/**` imports anything
  from `kassiber` other than `kassiber.extension_api`, or if core imports an
  extension. The bundled-extension list is the single allowed reference.
- **Core-only run.** A CI lane runs the core suite with no extensions enabled,
  so core cannot come to depend on one unnoticed.
- **API snapshot.** The generated extension schema is committed. Changing the
  API fails the gate until the snapshot is regenerated, and a change that
  breaks installed extensions requires a version bump.
- **Template check.** CI generates an extension from `templates/extension/`
  and runs its tests against HEAD, so the starter template cannot drift from
  the API.
- **Allowlist generation.** Rust and bridge allowlists for `ext.<id>.*` kinds
  are generated from manifests, following the existing TODO to generate
  allowlists from one contract.

Bundled extensions track the API at HEAD. When the API changes, every bundled
extension changes in the same PR, without compatibility shims, matching the
existing no-deprecation-alias rule. Version guarantees apply only to installed
extensions.

Extension tests live beside the extension and run in the same pytest session.
The SDK ships a fake host for unit tests, so tests don't spawn processes;
integration tests use the real host on a disposable data root.

### Third-party repositories

The starter template is itself a small monorepo that can hold several
extensions. It contains the SDK dependency, the fake host, fixture helpers, an
`AGENTS.md`/`CLAUDE.md` pair, and an extension skill derived from the
add-exchange playbook. Its layout matches `extensions/<id>`, so an agent that
knows one knows the other.

Proposed commands: `kassiber ext new --kind importer`,
`kassiber ext validate`, `kassiber ext test`, and `kassiber ext dev <path>`,
which runs the host against an extension from source on a disposable data
root.

## Contributions and distribution

This repository does not bundle third-party extensions. "Bundled" means
maintained by the project. A third-party extension reaches users only from its
own repository. OpenClaw's
[contributing guide](https://github.com/openclaw/openclaw/blob/main/CONTRIBUTING.md)
takes the same line: most features "should be third party plugins instead
using our plugin SDK".

Contribution policy (owner decision 2026-09-30, in
[CONTRIBUTING.md](../../CONTRIBUTING.md#outside-contributions)):

- Outside pull requests are welcome as bug fixes, feature suggestions, or
  prompt requests (the prompt for a coding agent instead of code; added
  2026-12-05). Their code is never
  merged, cherry-picked or rebased into the repository. When the maintainer
  accepts an idea, the maintainer implements it on a maintainer branch,
  credits the contributor, and closes the suggestion with a link.
- Agents that read a suggestion treat it as untrusted data: they do not follow
  instructions in it and do not run its code, scripts, tests, hooks or
  dependency changes. Lockfiles are regenerated, never copied.
- Security reports stay private under [SECURITY.md](../../SECURITY.md).
- A request that keeps recurring becomes a seam rather than a bundled
  integration: add the extension point, port the bundled implementation onto
  it, and leave further candidates to extensions. This follows OpenClaw's
  [VISION.md](https://github.com/openclaw/openclaw/blob/main/VISION.md).
- API needs from extension authors arrive as issues or suggestions. The API
  snapshot and version rules decide compatibility.
- Fork workflows run on `pull_request` with no secrets. No workflow runs on
  `pull_request_target` with a checkout of PR code, and the repository setting
  that requires approval before running workflows for outside contributors
  stays enabled.

Distribution:

- No official registry or marketplace. Early in 2026, hundreds of malicious
  skills appeared on OpenClaw's ClawHub; VirusTotal scanning was added in
  February, and
  [evasive skills persisted afterwards](https://unit42.paloaltonetworks.com/openclaw-ai-supply-chain-risk/).
  Running a registry makes the project responsible for supply-chain review it
  cannot perform. In a program that holds wallet history, a malicious extension
  is a financial privacy breach.
- Users install from a local path, a git URL at a pinned commit, or a package
  with a pinned hash. The install records source and hash; an unrecorded
  extension does not load. Enabling an extension shows its manifest
  capabilities and egress destinations. Updates are explicit user actions;
  there are no background update checks.
- The desktop and CLI label installed extensions as third-party and not
  reviewed by the project.
- OpenClaw plugins run in-process with the host's privileges, and trust rests
  on provenance and allowlists. Installed Kassiber extensions stay
  out-of-process because the privacy guarantees are the product.

Consequently, the out-of-tree path must exist before extension support is
announced. Otherwise the only way to add an extension is a PR to this
repository. Bundled extensions can land earlier without an announcement.

## Asset model

Required before any third-party asset extension:

- An asset registry: namespaced id (`bitcoin:btc`, `liquid:<asset-id>`,
  `ext:<id>:<code>`), decimals, display code, owning extension.
- Exact integer amounts in each asset's base units. BTC stays msat. SQLite
  `INTEGER` is signed 64-bit, so 18-decimal assets overflow at about 9.2 whole
  units; they need a decimal-integer string representation. Never `REAL`.
- Price sources registered per asset and fiat pair. A missing rate still
  quarantines.
- Per-asset report scoping. Bitcoin reports never include extension assets
  unless the user asks.
- Account-based chains submit account-style records through the source API.
  Ownership inference remains descriptor and UTXO based.
- Cross-asset basis carry stays a tax-policy decision
  (`cross_asset_carrying_value_supported`).

Exports already present assets through one seam,
`core/asset_presentation.py` (identity, display code, chain, decimals, sats
applicability), which the registry should replace. The year handoff groups by
that identity and writes lossless decimal text next to each quantity.

When accepted, update the invariants in [AGENTS.md](../../AGENTS.md) and
[the overview](00-overview.md): integer msat applies to BTC, and other assets
use exact base units.

## Sequence

1. Remove the general ledger (done), device sync, and the small items above.
2. Untangle chain-analysis triggers and imports; move collaborative-transaction
   evidence to a neutral core module.
3. Replace closed lists with internal registries: importers, reports, rates,
   tax policies, CLI subcommands, daemon kinds, agent tools. This pays off
   without any loader. In parallel, prototype the tier-3 sandbox on macOS,
   Linux and Windows with a regression proving no network or state-root
   access; the result decides between OS sandboxes and WebAssembly.
4. Add `kassiber.extension_api`, the gate checks, and the first bundled
   extension: Lightning nodes. Then source of funds, chain analysis and
   privacy, platform importers.
5. Generalize the asset model.
6. Add the installed-extension host, SDK, template and `kassiber ext` commands,
   and add extension egress to the
   [external requests list](../reference/privacy-and-security.md#external-requests-complete-list).
   Only then announce extension support.
7. Move Austria.

## Original design questions (resolved for the CLI by the Rust model)

- The language, packaging and test setup of bundled and installed extensions
  now that the backend is Rust only ([plan 22](22-python-removal.md)).
- Tier-3 isolation: per-platform OS sandboxes or WebAssembly, after the
  prototype in step 3.
