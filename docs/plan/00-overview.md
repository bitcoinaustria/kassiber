# Kassiber Plan Overview

**Status:** Living architecture map.
**Current source of truth:** code, README, AGENTS.md, and TODO.md.
**Rule for agents:** if this document and code disagree, inspect code and update
the docs in the same change.

## Product

Kassiber is local-first Bitcoin accounting with a desktop app and a first-class
CLI. The backend is a Rust workspace whose `kassiber` binary serves the CLI,
the desktop daemon, the MCP server, and the operator broker. The desktop is a
native Rust app built with Rune (`crates/kassiber-desktop`) and runs that
binary as a sidecar daemon. The Tauri 2 + React shell of
[01-stack-decision.md](01-stack-decision.md) and the historical roadmap in
[04-desktop-ui.md](04-desktop-ui.md) was removed in its favour; the last
commit with `ui-tauri/` is `1c8065d4b`.

It owns wallet sync/import, local storage, provenance, metadata, attachments,
transfer pairing, review/quarantine workflows, CLI/desktop UX, and
accountant-facing BTC subledger exports. Source-of-funds reporting is in scope
as a reviewed, path-scoped provenance report, not as chain-surveillance scoring.

Kassiber's own Rust [tax engine](../reference/tax-engine.md) owns the crypto
lot/tax calculation path. It replaced RP2 under
[plan 20](20-kassiber-tax-engine.md); RP2's results remain as frozen test
fixtures. Wallet buckets and personal tax journals are not double-entry books.
The opt-in general ledger of
plans 17/18 was removed on 2026-09-30 under [plan 19](19-extensions.md#removed).
Independent business apps can use the [extension SDK](../reference/extensions.md).

AI assistance extends through scoped local processing and explicitly approved
remote disclosures under the existing daemon, secret, and consent contracts.

Out of scope unless a future design says otherwise:

- invoice issuance in core, payment initiation, RKSV, EBICS, and FinanzOnline transmission;
  reviewed VAT/tax supporting records do not imply an automatic filing engine
- a general ledger, double-entry bookkeeping, or K1/K2 corporate-tax
  working papers in core
- remote multi-user service
- mobile
- broad altcoin product scope in core beyond
  [24-crypto-assets.md](24-crypto-assets.md) (other crypto assets from
  exchange syncs and provider exports, opt-in per wallet); third-party asset
  previews run in the [offline extension SDK](../reference/extensions.md)

## Current Architecture

- backend binary: `crates/kassiber` (`kassiber`), serving the CLI, the JSONL
  daemon, the MCP server, and the operator broker
- command line: `crates/cli`; daemon protocol: `crates/daemon`; machine
  envelope and error type: `crates/envelope`
- shared core: the other crates under `crates/` (storage, wallets, custody,
  journals, reports, AI, network routes and the rest); see
  [crate guidance](../../crates/AGENTS.md)
- desktop app: `crates/kassiber-desktop` (its own Cargo workspace), over the
  daemon contract
- storage: SQLite under the OS-native per-user app-data root, with meaningful
  `~/.kassiber` state moved there once when the native target does not exist
- storage shape: one DB per project under `<state-root>/projects/`
- tax engine: the `kassiber-tax-core` crate in `tax-engine/core`
  ([contract](../reference/tax-engine.md)); RP2's results are frozen test fixtures
- machine envelope: `{kind, schema_version, data}` for success, structured
  `error` envelope for failure

The production accounting path is observations and reviewed evidence →
custody computation (`crates/custody`) and journal composition
(`crates/journals`) → finalized tax projection → tax engine → stored journals
and reports. See
[the tax implementation boundary](../reference/tax.md#implementation-boundary)
and [the daemon contract](../reference/daemon.md#desktop-invoke-contract).

## Product Invariants

- local-first by default
- CLI stays first-class
- no bundled browser runtime; no separately-installed user runtime (the
  desktop is a native binary; the `kassiber` sidecar binary ships inside the app)
- Bitcoin-first; L-BTC is in scope
- BTC amounts are integer msat
- reports are trusted only after journal processing
- ambiguous tax semantics quarantine instead of being guessed
- every observed quantity is represented exactly once, while unresolved
  custody never becomes a taxable event
- secret-bearing success output stays redacted/safe for agents
- docs and command behavior move together

## Reading historical plans

Plan 02 records completed extraction. Plan 04 is the historical desktop roadmap;
use current reference docs for commands and TODO for unfinished gates. Plans
16 (Austrian corporate-tax handoff), 17 and 18 describe the general ledger
removed under plan 19; their code is preserved at git tag
`archive/general-ledger`. The chain-analysis audit records a dated baseline.
Shipped design documents retain their domain invariants; historical
checklists and test counts are not current delivery evidence.

## Track Status

| Track | Status | Current direction |
|---|---|---|
| Core extraction | Landed | keep logic in shared core, not CLI/UI copies |
| Attachments | Landed | use shipped `attachments`; keep links/file blobs bounded |
| Austrian tax path | Active | processing and review-gated E 1kv PDF/XLSX export work; domestic-provider KESt metadata pending |
| Kassiber tax engine | Active | phases 0-4 implemented: the pure Rust engine is the only engine, with RP2-identical results pinned by frozen RP2 fixtures; phase 4 moved the boundary to the finalized projection, froze the phase-3 adapter as a test oracle (removed with Python; its results stay as frozen fixtures), and retired its RP2-shaped mirror (authoritative Austrian fixtures and version provenance still open), per [20-kassiber-tax-engine.md](20-kassiber-tax-engine.md) |
| Rust backend | Implemented | the Rust `kassiber` binary is the whole backend per [21-rust-backend.md](21-rust-backend.md); Python was removed under [22-python-removal.md](22-python-removal.md), and the last Python commit is tagged `archive/python-backend` |
| Organizational accounting and AI | Removed | plans 16-18 removed 2026-09-30 under plan 19; code preserved at git tag `archive/general-ledger` |
| Desktop UI | In progress | native Rust app on Rune with the `kassiber` binary as sidecar daemon, see [desktop](../reference/desktop.md); the Tauri 2 + React shell of [01-stack-decision.md](01-stack-decision.md) and [04-desktop-ui.md](04-desktop-ui.md) was removed |
| Project storage | Implemented | per-project databases; [compatibility](../reference/database-compatibility.md) covers legacy upgrades |
| External documents | Design | reconcile BTC evidence without becoming ERP/invoicing |
| Source of funds | v1 landed | desktop review workstation, reviewed transaction-flow links, disclosure preview, immutable snapshots, and gated PDF export |
| Custody lineage | Design/active | separate quantity from tax, reconcile complete policies automatically, and review durable missing-wallet bridges |
| Local chain analysis | Audited / proposed expansion | share observed graph facts across transaction understanding and privacy; keep ownership hypotheses, observer knowledge and economic meaning separate |
| Extensions | SDK v1 | [Offline Wasm SDK](../reference/extensions.md), native forms and portfolio previews, typed encrypted histories with recovery, erasure and compatible upgrades in CLI and desktop, host-rendered invoices, reviewable crypto drafts and scoped wallet reports. See [plan 19](19-extensions.md) for remaining proposals. |
| Smart Import and history | Planned | [Plan 25](25-smart-import.md) coordinates local intake, migration, static multi-asset history, assisted investigation, private provenance and review. Start with the [parallel backlog](../../TODO.md#smart-import-and-history). |
| Packaging | Release-gated | bundled CLI runtime; public releases follow [local signing and notarization](../reference/macos-release.md) |

## Stack

Backend: a Rust Cargo workspace (`crates/`, `tax-engine/core`) built into one
`kassiber` binary.

Desktop: a native Rust UI built with [Rune](https://github.com/anomalyco/rune)
(`crates/kassiber-desktop`), with the `kassiber` binary running as a
long-lived sidecar daemon over stdin/stdout JSONL. It replaced the Tauri 2 +
React + TypeScript shell that [01-stack-decision.md](01-stack-decision.md)
chose and [04-desktop-ui.md](04-desktop-ui.md) planned; see
[desktop](../reference/desktop.md) for the current app.

## Doc Index

- `01-stack-decision.md`: original desktop stack ADR (Tauri + React + sidecar
  daemon; the sidecar is the Rust binary since plans 21 and 22, and the Rune
  app replaced the Tauri shell)
- `02-core-extraction.md`: archived Phase 0 extraction reference
- `03-storage-conventions.md`: project-bundle storage target
- `04-desktop-ui.md`: historical desktop implementation roadmap
- `05-attachments.md`: attachment/link boundary
- `06-austrian-tax-engine.md`: Austrian engine boundary and E 1kv direction
- `07-austrian-tax-open-questions.md`: unresolved AT assumptions and review gates
- `08-external-document-reconciliation.md`: BTC-side evidence/reconciliation boundary
- `09-source-of-funds.md`: source-of-funds report boundary and flow-link design
- `10-secret-management.md`: SQLCipher/backup secret-handling boundary
- `11-exit-tax-deemed-disposal.md`: Wegzugsbesteuerung / deemed-disposal report design
- `12-collateralized-loans.md`: collateralized-loan leg modeling
- `13-device-sync.md`: removed cross-device / multi-user sync design (removed 2026-09-30 per plan 19; archived at tag `archive/device-sync`)
- `14-custody-lineage.md`: custody quantity/tax separation, durable
  missing-wallet bridges, and long-horizon reconciliation
- `15-custody-simplification.md`: bounded simplification after the custody
  lineage implementation
- `16-cost-basis-pools-and-employment-compensation.md`: country-configurable
  pool scope, exact cross-pool basis carry, and compensation-as-acquisition
  handling across Kassiber and RP2
- `17-local-chain-analysis.md`: audited current capabilities, primary-source
  research and shared local investigation architecture for Bitcoin, Liquid
  and the user's Lightning evidence
- `16-austrian-corporate-tax-handoff.md`: removed K1/K2 corporate-tax
  handoff research (historical)
- `17-general-accounting-and-private-ai-spec.md`: removed general-ledger
  specification (historical)
- `18-general-accounting-pr-stack.md`: removed general-ledger delivery stack
  (historical)
- `19-extensions.md`: Rust SDK and WebAssembly host, extension boundaries,
  removals and historical proposals
- `20-kassiber-tax-engine.md`: RP2 replacement by a Kassiber-owned Rust tax
  engine, parity requirements, country manifests, and phases
- `21-rust-backend.md`: moving the whole backend to Rust and retiring Python:
  contracts, transition, recorded-corpus verification, and stages
- `22-python-removal.md`: inventory and order of operations for deleting
  Python after the Rust cutover, and how frozen goldens are regenerated
- `24-crypto-assets.md`: other crypto assets from exchange syncs and
  provider exports, opt-in per wallet (`asset_scope`), exact units, swap
  legs, and Austrian basis carry

### Smart Import and history plans

The following plans describe proposed work. The shared example and integration
milestones live in plan 25. Existing behavior remains in the references.

- [25. Smart Import and universal onboarding](25-smart-import.md) covers
  safe intake, previews, plans, receipts and repeat imports.
- [26. Tax platform migration](26-tax-platform-migration.md) covers
  overlapping sources, comparison and prior filings.
- [27. Historical multi-asset accounting](27-historical-assets.md) extends
  plan 24 with file-only history and valuation coverage.
- [28. AI investigation](28-ai-investigation.md) starts with evaluation
  and adds bounded reads, findings and resumable review.
- [29. Private provenance](29-private-provenance.md) separates origin
  claims, identity exposure and observable linkage.
- [30. Historical reconstruction](30-history-reconstruction.md) covers
  P2P payments, forgotten wallets and movements across rails.
- [31. Interactive history](31-history-timeline.md) connects overview,
  wallet lanes and investigation.
- [32. Privacy-aware coin control](32-privacy-coin-control.md) compares
  selected inputs within the watch-only boundary.

## Highest-Risk Drift Points

- treating historical phase lists as live work
- implementing schema sketches without checking shipped tables
- describing target project storage as current behavior
- reintroducing general-ledger records or making organizational setup
  mandatory for private portfolio users
- treating source-of-funds reports as automatic proof when reviewed links or
  source evidence are missing
- duplicating crypto lot math outside the tax engine, changing its results
  outside a reviewed plan 20 change, or assuming its personal-tax result is
  always a valid organizational book carrying value
- forgetting to re-run journals after metadata, pricing, pairing, or exclusion
  changes

## Next Executable Work

Use `TODO.md`. This overview is for orientation, not task assignment.
