# Active backlog

Keep the next action and completion condition here. Product direction and
architecture decisions live in [the plan overview](docs/plan/00-overview.md);
working rules and verification live in [AGENTS.md](AGENTS.md) and
[CONTRIBUTING.md](CONTRIBUTING.md). Remove completed tasks after preserving any
lasting contract in its owning reference. Git history retains prior checkpoints.

## Python removal

Since the stack's B8 layer the Rust binary has production authority, and
[plan 22](docs/plan/22-python-removal.md) removes Python; the last Python
commit is tagged `archive/python-backend`. In the Rust backend sections below,
Python, census, shadow and hybrid comparisons describe how the port was
verified: those lanes ended with the removal. Acceptance now runs on frozen
goldens and `crates/mutation-check`; the nightly session replay was retired in
December 2026. Items that only fixed or compared Python were removed.

- [ ] Owner sign-off on the Rust-blessed export goldens listed in
  [plan 22](docs/plan/22-python-removal.md#rust-blessed-export-goldens-owner-sign-off-required).
- [ ] Verify the [extension worker](docs/reference/extensions.md#worker-isolation)
  on native macOS and Windows, including IPC denial tests and running
  a locally built SDK project from a packaged install.
- [ ] Rename the `requires_python_migration` error code: no Python migration
  exists any more, but the code is a public contract (desktop, AI references,
  goldens), so the rename needs its callers updated together.
- [ ] `freshness_job_failed` reports `error_class` `builtins.EngineValueError`
  where Python reported `kassiber.core.engines.errors.EngineValueError`; pick
  a Rust-native class naming and document it.
- [ ] Decide whether these Python-only comparisons need a Rust replacement or
  can stay retired: the Austrian Neu cutoff copies comparison, the
  tax-country end-to-end modules, the Bitpanda importer tests and the AI tool
  schema budget test.

## Wallet import by QR code

- [ ] Open a camera on Linux and Windows too. The scanner has one on macOS only;
  elsewhere animated codes are read from a text file with their frames.
- [ ] Scan the animated account codes of physical devices. The decoder follows
  the published BC-UR examples, hummingbird's and Keystone's own test data, and
  has not met a real display yet.
- [ ] Read the remaining record types if a device needs them: `output-descriptor`
  and `account-descriptor` (BCR-2023-010, -019), Keystone's `crypto-multi-accounts`,
  and the JSON with `bip44`, `bip49` and `bip84` accounts that Passport shows for
  Sparrow. They are refused today.

## Hardware wallets over USB

- [ ] Read a Ledger and a BitBox02 on physical devices on macOS, Linux and
  Windows: locked, Bitcoin app closed, declined, pairing refused, in use by the
  vendor app, unplugged during a read, and plugged in between two searches.
  A COLDCARD was read on macOS with the same driver code.
- [ ] Read a Trezor (Model One, a touch model and a Safe 7, whose newer protocol
  is not implemented), a Jade and a Specter DIY on physical devices on all three
  systems. Only synthetic devices have answered this code so far.
- [ ] Decide whether Kassiber should unlock a Jade itself. That needs a PIN
  server on the network with explicit consent.

## Test purge follow-ups

The December 2026 purge deleted about 2,500 low-signal tests and retired the
nightly session replay. Left over:

- [ ] Replace the restored byte goldens with focused assertions. Two rounds
  brought back the deleted tests that were the only killers of a real rule:
  66 for security, privacy and money rules, then 248 more after every dropped
  rule was read by meaning and its mutation run against the surviving tests
  (lists in `/srv/build-fast/scratch/test-purge/restore-list.json` and
  `/srv/build-fast/scratch/test-purge/mut/restore-batch*.json`). Many are
  whole-output Python-parity goldens that pin far more than their rule.
- [ ] Merge round: fold the 919 tests the triage marked MERGE into about 300
  table tests (`/srv/build-fast/scratch/test-purge/triage/*.tsv`, verdict
  MERGE).
- [ ] `crates/wallets/tests/analysis_recovery.rs` never runs in CI, because
  the workspace pass doesn't enable `kassiber-wallets/test-harness` (the
  freshness replays now have their own step). Its two tests take minutes:
  speed them up and wire them in, or delete them.
- [ ] The desktop scene check (`scenes_are_accessible_and_translated`) never
  runs in CI. Each Transactions scene waits out a 30 s load deadline on an
  empty book.
- [ ] The desktop scene check waits for the book only in `chart-` scenes. Until
  it did, they passed without drawing a chart. Check the other Overview scenes
  the same way: assert their widget is drawn, and settle first.
- [ ] Remove the now-unused `KASSIBER_TEST_SQLITE_SEED` hook
  (`kassiber_store::seed_test_prng`).
- [ ] `interpretation::partial` in `crates/custody` and the tax engine's
  `prepare` operation have no production caller.
- [ ] Remaining slow tests:
  - `publication_every_write_failure_restores_encrypted_book_state_across_restart`
  - the two store write-lock KEEP tests that still hold 700 ms
  - the sync host-limit test's 5 s hold timeout
  - the envelope `reviewer_corpora` extra seeds, now `#[ignore]`d and in
    need of a nightly job
- [ ] Owner decision: the desktop's `decimal_btc_rounds_like_the_daemon`
  rounds sub-msat input, but AGENTS.md says such input is refused.

## Rust backend R0

Stage R0 of [plan 21](docs/plan/21-rust-backend.md#stages). The toolchain,
workspace, CI caching, `crates/pydecimal`, `crates/pyjson`, the contract and
test-disposition inventory, the session harness, the Rust no-egress guard, and
the feasibility spikes are in place; these remain:

- [ ] Add test-only clock and entropy injection for whole CLI and daemon runs,
  so whole-run goldens compare strictly. The custody build clock and its hash/id
  golden vectors are in place.
- [ ] Validate the spike conditions natively on Windows: SQLCipher packaging
  and keyring formats. macOS passed on 2026-11-07, including the Touch ID
  helper's identity check against a Developer-ID-signed Rust sidecar; see
  [macOS validation](docs/reference/macos-validation.md), which also lists the
  macOS-only test failures and drift to fix.
- [ ] Validate the Rust HTTPS/HTTP foundation on Windows and Linux release
  targets and run its owned-loopback regressions outside restricted sandboxes
  (macOS passed with the 2026-11-07 fixture fix). The gate, inventory,
  TLS/HTTP/proxy adapters and bypass scanner are in
  [the Rust egress reference](docs/reference/rust-port-egress.md); service slices
  still need their own consent, envelopes and integration proof.

## Rust backend R2

The [raw custody v1 snapshot, pure Python stages and Rust components/evidence/interpretation/gaps/quantity stages](docs/reference/custody-engine.md)
are in place with required shadow/census comparison, CPython parser vectors,
raw latest review rows and killed stage mutation catalogs. Python, the
reference these stages were compared with, is removed
([plan 22](docs/plan/22-python-removal.md)); frozen recordings and goldens
stand in for it, and every subsequent stage needs its own killed mutation
entries.

- [x] Finish native component reconciliation and complete interpreter composition;
  [interpretation now participates in full-stage comparison](docs/reference/custody-engine.md#complete-interpretation-checkpoint-r2c).
- [x] Port bounded gap search over the captured SQL worklist, including matcher
  capacity and source blockers; [gaps now participates in full-stage comparison](docs/reference/custody-engine.md#gap-search-checkpoint-r2d).
- [x] Complete quantity arbitration and runtime composition, including gap
  holds, whole-state issues and scoped tax barriers;
  [quantity now participates in full-stage comparison](docs/reference/custody-engine.md#complete-quantity-runtime-checkpoint-r2e).
- [x] Complete finalized tax projection and compare it before journal fusion;
  [the raw adapter and whole-stage gate](docs/reference/custody-engine.md#whole-stage-parity-gate)
  cover the inherited books and recorded requests. Finalized projection now
  participates in PyO3, census, custody-shadow and replay; decision-only calls
  explicitly skip it. Rust results remain comparison-only and snapshot v1
  remains raw-only.
- [ ] Join custody and the tax engine in one `journal` operation only after
  every stage passes the frozen oracle, generated books and corpus comparisons.
  The [R2g request-builder checkpoint](docs/reference/custody-engine.md#rust-journal-request-builder-checkpoint-r2g-step-1)
  ports request construction; [fusion harness integration](docs/reference/custody-engine.md#fusion-harness-integration-checkpoint-r2g-step-3)
  compared requests and ledger responses with Python before its removal.
  Generated/retained/fresh replay campaigns pass; 2,211 inherited mutation
  recipes still need rerunning with `crates/mutation-check`. Post-ledger
  journal joins remain outstanding.

## Rust backend R3 storage

- [x] Resolve the historical Python custody-view idempotency blocker and verify
  the private ordered Rust compatibility pass: both pair-free fixtures have
  exact first-pass dumps and unchanged Python reopen in plaintext/SQLCipher;
  both original fixtures retain exact prefixes and the explicit R2 refusal.
  This is fixture acceptance, not complete R3 acceptance.

The real binary now wires supported creation/open/unlock, compatible ownership,
ordered compatibility, hidden-home cutover and legacy project migration through
`init`, `status` and the daemon. Complete acceptance remains below.

- [x] Port authored pair/payout consolidation, revisions/issues, the legacy
  pair fee review and componentless dismissal recovery into the store's
  migrating open (installed custody layer); every frozen Python migration,
  both original fixtures included, matches exactly in plaintext and SQLCipher
  ([legacy custody migrations](docs/reference/database-compatibility.md#legacy-custody-migrations-in-the-rust-store)).
- [x] Port private legacy flat-book/project migration with exact logical database
  dumps, file bytes/modes and cross-runtime crash recovery; keep the Python fix
  independently applicable. Explicit network partition export belongs to R5.
- [ ] Complete remaining R0 `store` dispositions and full historical migration
  acceptance; supported runtime integration is not full R3 acceptance.
- [ ] Complete storage crash/backup and Windows/macOS acceptance, then wire
  maintenance commands with safe journals and credential stale guards.
  Include the storage-root symlink differential tests on a native Mac, where
  `$TMPDIR` really sits under `/var` -> `/private/var`
  ([storage roots and symlinks](docs/reference/rust-store.md#storage-roots-and-symlinks)).
- [ ] Decide with the owner whether backup restore should resolve its staging
  root. The store refuses a restore staged under a linked `$TMPDIR`, which is
  every standard Mac (Python refused it too). If it should resolve, change the
  store's staged-source check.

## Rust backend R6 AI providers

The [R6-6a checkpoint](docs/reference/rust-shell.md#ai-providers-http-streaming-and-discovery-r6-6a)
serves the provider store, model discovery and connection tests for HTTP
providers natively; the [R6-6b checkpoint](docs/reference/rust-shell.md#ai-provider-broker-client-r6-6b)
adds the provider broker client for CLI agent runtimes.

- [x] R6-6a: provider kinds and `ai` leaves, the shared store (document OCR
  included), the streaming HTTP client, the discovery cache.
- [x] R6-6b: the provider broker client and its gated process route, so CLI
  agent runtimes (`ai.provider_runtime.status` probes, model listing and
  connection tests on `*-cli://default` rows) stop answering `not_implemented`.
- [ ] Build and run the broker's Windows paths on Windows: the client's
  (`TerminateProcess`, `USERPROFILE` expansion, `tests/broker_windows.rs`) and
  the Rust provider broker's (`PATHEXT` lookup, the named-pipe tool bridge,
  agent termination).
- [x] Settle where packaged builds find `provider_broker/index.mjs` (R7).
  Superseded by [plan 23](docs/plan/23-rust-provider-broker.md): the binary
  serves the broker, and Linux CLI packages install `/usr/bin/kassiber` again.
- [x] Plan 23 step 1: `crates/provider-broker`, `kassiber --provider-broker`
  and `--provider-broker-mcp`, and the daemon's switch away from Node.
- [x] Plan 23 step 2: port the Claude and Codex, ACP and OpenCode adapters and
  their tests.
- [ ] Release blocker for the first release with the Rust provider broker:
  run one real chat turn with a tool call per provider (Claude, Codex,
  OpenCode 1 and 2, Copilot) against `kassiber --provider-broker`, and one
  tool turn on Windows (named-pipe bridge, `PATHEXT`) or say in the release
  notes that CLI providers on Windows are untested. The port was proven only
  against fake CLIs replaying the TypeScript broker's wire traffic.
- [ ] Rust provider broker follow-ups (plan 23 reviews), hardening of
  behaviour the TypeScript broker shared:
  - Hash the Codex session cursor over the tools as the daemon sent them, not
    the parsed definitions (a reordered tool field would start fresh threads
    instead of resuming).
  - Cap provider stdout lines (Codex, ACP) and OpenCode 1 event frames; only
    OpenCode 2 is bounded.
  - Fail the turn on a `tool_results` line serde cannot read, and when OpenCode
    1's event stream never opens, instead of waiting for the daemon's watchdog.
  - SIGKILL an ACP agent that ignores SIGTERM before removing its home, and
    refuse new provider launches once termination cleanup has started.
  - A black-box test that SIGTERM mid-turn kills the agent and removes the
    turn's directories.
  - Fall back to a short temporary directory when the tool bridge's socket
    path would exceed the platform's `AF_UNIX` limit (a long `TMPDIR` now
    fails tool turns, as it did in TypeScript).
- [x] Plan 23 step 3: remove the TypeScript broker, its npm packages and the
  `provider_broker/` packaging.
- [x] CLI proxy providers ([reference](docs/reference/ai-cli-proxy.md)):
  `kind = "cli_proxy"` for a CLIProxyAPI server, model discovery only on an
  explicit test or refresh, each model's format from its family, the
  desktop wizard's CLI proxy flow; Python refuses the kind.
- [x] The Rust CLI's `ai providers create|update --kind cli_proxy` (a
  Rust-only grammar, documented in rust-shell.md).
- [ ] Run the CLI proxy against a real CLIProxyAPI once (only loopback fakes
  so far).

## Rust backend R5 desktop projections

The [completion checkpoint](docs/reference/rust-shell.md#desktop-projections-r5-completion)
serves **14/15** requested unassigned desktop kinds natively, plus
`ui.maintenance.run` and report-read wallet refresh behind the book's
freshness policy. Remaining:

- [x] Serve `ui.transactions.graph` public reference lookups through
  `kassiber-net` with exact-action consent
  ([sources gaps](docs/reference/rust-native-wallet-gaps.md#native-sources-round-2) S9); a Core RPC
  backend reached in the list still refuses with `not_implemented`.
- [ ] Extend report-read refresh to rates, BTCPay, Lightning and Silent
  Payments sources and the no-backend `ui.wallets.sync` path; these refuse with
  `not_implemented` before any job runs.
- [ ] Port `ui.review.request_input` once the native review loader is accepted
  for production routes (review workflow slice).

## Rust backend R5 desktop settings and sync status

The [desktop settings checkpoint](docs/reference/rust-shell.md#desktop-settings-and-sync-status-r5)
serves 7 of the 8 requested desktop request kinds natively; the two progress
events were already native.

- [x] Freshness: `ui.freshness.status` and `ui.freshness.configure`.
- [x] Maintenance: `ui.maintenance.settings` and `ui.maintenance.configure`.
- [ ] Maintenance: `ui.maintenance.run`. It needs the native report-blocker
  snapshot (`ui.report.blockers`, which needs workspace health), the report-read
  journal prelude from the desktop-projection slice, and native report-read
  wallet sync for `sync=always|if_enabled`. Until then it answers
  `not_implemented`.
- [x] Backends: `ui.backends.list` and `ui.backends.lightning.test`.
- [x] Wallet sync status: `ui.wallets.utxos`; `ui.wallets.sync.progress` and
  `ui.freshness.run.progress` events stay covered by the freshness product suite.

## Rust backend R5 rates

The partial [rates checkpoint](docs/reference/rust-shell.md#rates-service-checkpoint-r5-partial)
implements six CLI leaves, four daemon kinds and the shared cache/provider API.

- [ ] Complete desktop rebuild after pricing/journals are ported, preserving
  rollback, profile scope and transaction-price provenance.
- [ ] Finish the native rates intent inventory and the remaining provider
  error/Retry-After-date, archive/resource, label-context and installed-resource
  parity gates documented in the checkpoint before calling the slice complete.
- [ ] Let the live price providers fetch other coins than Bitcoin, still one
  provider at a time and without a silent fallback. Their
  [history](docs/reference/price-history.md) already covers any coin.

## Rust backend R5 setup

The [first setup boundary](docs/plan/21-rust-backend.md#r5-setup-first-partial-boundary)
serves 35 CLI leaves, 27 desktop kinds and the owner-only backend reveal kind
through the shared setup crate.
`commands describe` returns the complete Python catalog.

- [x] Port the four project CLI commands, including selection and encrypted creation.
- [x] Port the five network CLI commands and six desktop network kinds,
  including closure-checked encrypted partition exports.
- [x] Port offline commands and both machine-preference desktop kinds.
- [x] Port backend configuration/secrets commands, seven desktop configuration
  kinds and current local Core credential references. Five explicit backend probes and Core detection use the consent-bound chain
  transport slice; Lightning probing still requires its node-snapshot adapters.
- [x] Port workspace desktop mutations and profile reset/snapshot/display labels.
- [ ] Port AI setup projections and their frozen-book access checks.
- [x] Port owner-only daemon `backends.reveal_token` with its fresh local-auth
  round-trip; the CLI `backends reveal-token` is already native.
- [ ] Run the remaining setup disposition modules and mixed daemon sessions
  outside the sandbox; a focused setup pass is not complete slice acceptance.

## Rust backend R5 workspace shell (partial)

The [workspace shell](docs/reference/rust-shell.md#workspace-shell-r5) serves
projects, overviews, health, next actions, badges, onboarding and desktop
encryption setup, diagnostics snapshots, `update` and `verify-download`
natively; generic `cancel` keeps Python's refusal.

- [x] Port `ui.logs.snapshot` with a bounded, redacted RAM log ring that mirrors
  the base's shared redaction scanner.
- [x] Port `ui.egress.snapshot`: the ledger projection, runtime/AI allowlist and
  database-header proof over `kassiber-net`'s ledger.
- [x] Port `update` and `verify-download` with Python's signature verification;
  fetch only after the explicit update action, through `kassiber-net`.
- [x] Bind Alpha.9 packages, approved source and changelog to the signed
  tag and manifest, with click-only desktop download and installer handoff.
- [x] Verify release signatures in process with `ssh-key` instead of the
  `ssh-keygen` subprocess, with 106 frozen `ssh-keygen` verdicts.
- [x] Mirror the round-5h/5i redaction scanner in `kassiber-envelope` and the
  desktop supervisor, with shared fixture vectors, all six generators, per-shape
  scaling and mutations; see
  [the secret floor mirror](docs/reference/rust-shell.md#secret-floor-scanner-5i-mirror).
- [ ] Port the non-redaction Python reference fixes merged with round 5i
  (`t3code/python-reference-fixes-5i`) to the Rust backend: the 1e19 price
  bound and `invalid_transaction_price`/`split_payout_requires_review`
  quarantines, value-only import totals, staged CSV writes with device/pipe
  targets, Esplora/Electrum history-anchor proofs, the freshness-count query
  and new-name automatic diagnostics reports.
- [ ] Add a loopback release-server test for `update --check` that covers the
  fetch, cache write and rendering without contacting GitHub.
- [ ] Decide how overview relative labels read naive timestamps (Python read
  them in the local zone).

## Rust backend R5 chain clients (partial)

- [x] Add consent-bound Esplora/mempool, Electrum TCP/TLS and Core RPC clients,
  plus HTTP, Electrum, Core, BTCPay and local Core-detection probes.
- [x] Port `ui.backends.lightning.test` over the native LND/CLN report clients,
  which now keep the node alias, network, height and peer count.
- [x] Port `ui.connections.node.snapshot` over the same clients; `NodeSnapshot`
  also carries the redacted AI projection for the R6 tool
  ([connections](docs/reference/rust-shell.md#connections-r5)).
- [x] Port the BTCPay connection kinds (key guide, test, discover, create,
  provenance sync and review) and their CLI leaves over consent-bound
  Greenfield calls ([BTCPay](docs/reference/rust-shell.md#btcpay)).
- [x] Port `wallets sync` for file-sourced wallets and Bull Bitcoin export
  routes ([wallet sync routes](docs/reference/rust-shell.md#wallet-sync-routes)).
- [x] Port BTCPay wallet sources, payment ledgers, provenance enrichment of
  file-sourced wallets and `wallets sync-btcpay`
  ([wallet sync routes](docs/reference/rust-shell.md#wallet-sync-routes)).
- [x] Enrich mapped descriptor wallets with BTCPay provenance during chain publication.
- [ ] Port BTCPay provenance enrichment on node-wallet sync.
- [ ] Add main #707's `ownership` count to the native auto-pair summary (S4)
  ([connections](docs/reference/rust-shell.md#bull-bitcoin-wallet)).
- [ ] Complete failure-path/TLS/proxy differential fixtures across all backend
  forms, including HTTP probe prefix-only/large-body reads, before declaring
  full chain-client parity.

## Rust main sync 1

[Main sync 1](docs/reference/rust-main-sync.md) inventories main #672 to #714
against the Rust port and slices the gaps.

- [x] S1: the Rust store opens and migrates books the current Python wrote
  (accepted coarse price, provider `agent_access`, `ai_provider_checks`, the
  widened custody AI consent CHECK) and the command registry, `describe` and
  capabilities follow main. New leaves and kinds stay `not_implemented`.
- [x] S8: `wallets list` and `ui.wallets.list` carry each wallet's
  `completeness_class` and `scan_bounds`; `transactions verify` is native.
  The AI-only `ui.transactions.verify` tool follows with S12.
- [x] S9: `ui.transactions.dashboard` reports `bucketSize` and
  `history.years`, accepts the four-year range and auto-selects only the
  ranges the page offers.
- [x] S10: `ui.workspace.health`, `health`, `ui.next_actions` and
  `next-actions` define each counter (`definitions`).
- [x] S3: the request builder holds only an unaccepted or changed coarse
  price; projected rows carry the reviewed price; the metadata service
  records, lists and reverts an acceptance. `accept_coarse_prices` arrives
  with S4.
- [x] S5: quarantine rolled up by root cause: `journals quarantine groups`,
  resolve by `root:` group with the measured or unmeasured effect, and the
  summary's `fiat_currency`, counter definitions and semantics-aware
  freshness. The AI-only `ui.journals.quarantine.groups` arrives with S12.
- [x] S7: the Reports screen payload and indicative tax (including the
  empty-root `jurisdictionCode`), the crypto Kennzahlen from 1 March 2022 in
  every report and export, the E 1kv refusals, the exit-tax old rules and
  `explanationReference` on journal events.
- [x] S2: qualified transaction references through one lookup, including
  `ui.transactions.resolve`'s shared-txid rows.
- [x] S6: dismissals mark journals stale; `transfers dismissals list|delete`
  and their kinds; suggestion `exclusions`.
- [x] S11: custody component remediation on blocked plans and activations.
  The AI-only revision boundary stays with S12.
- [x] S4: the review workflow's term operations (`pair`, `dismiss_pair`,
  `undismiss_pair`, `custody_gap`) and `accept_coarse_prices`; per-year tax
  figures in plan effects and the `delta` in artifacts and receipts; cases'
  `fiat_currency`; badges' `review` and `definitions`; the cached transfer
  candidate recounts and `ui.journals.process`'s `auto_pair`.
- [x] Refresh the transfer fixtures S1's added transaction column broke
  (`component_reads.json`, `pairing_services.json`) and port #684's results
  (`transfers rules delete` returns the rule, `transfers unpair` the pair).
- [x] Keep one port of the indicative tax and the 1 March 2022 Kennzahl rule:
  the review's per-year figures read `kassiber_reports::tax_estimate` and the
  Reports screen's Kennzahl summary, as Python's review does.
- [x] Regenerate the stored Python dumps that predate S1's 113-table schema;
  books built from the frozen `privacy_hygiene_seed.sql` keep its 112 tables
  and their checks read the seed's tables.
- [x] S12: the R6 crates follow main through #714 (AI catalog, providers,
  tools, MCP grants, chat files and uploads, visuals); see
  [after S12](docs/reference/rust-main-sync.md#after-s12).
- [x] S12 remainder: `ui.wallets.import_attachment.plan/apply` and
  `import_document.plan/apply` (after S8's wallet completeness), and
  `ui.wallets.read_document` (its model call off the request loop).
- [x] Inspect staged workbooks, match records offline, and require separate
  confirmation for watch-only wallet ownership and private payment links.
- [ ] Verify case coverage on a representative anonymized legacy workbook.
- [x] S1b: every workspace crate's tests pass on the S1 schema. Whole-book
  checks compare table names with the store manifest, and frozen oracle
  dumps are upgraded by `tests/rust_port/upgrade_schema_dumps.py`; see
  [after S1](docs/reference/rust-main-sync.md#after-s1).
- [ ] Assign the two differences S1b found that no slice lists: `assetId` on
  foreign-asset legs in `ui.transactions.graph` (#679), and the cached swap
  count leaving out ownership-graph moves (#707,
  `daemon_freshness._review_move_count`).

## Rust port of Python fix round 8f

The 8f port brings rounds 8b to 8f into the
Rust stack; the merge also carries rounds 5 to 5d and 8.

- [x] Store: import batch sequence, `synthetic_import_duplicate_reviews`, the
  legacy pair fee audit (candidates left for Python).
- [x] LND paging, Electrum txid verification, Wasabi integer amounts, ledger
  amount units and suffix aliases, Lightning CSV publication, per-row
  non-finite cross-check values.
- [x] ID-less CSV economic identities, import matching, duplicate holds in the
  native custody build, confirm-distinct and legacy pair repair reviews,
  partitions and resets.
- [x] Legacy pair fee component validation and its review guidance, with
  round 8's pair authoring (ae0ddfca0) it depends on.
- [x] Stamp journal calculation semantics 7 in Rust, with the fixtures that
  seeded 2 as current regenerated.
- [x] Close what the cleanup round left of the stale-fixture work: the
  bucket fix, an infinite stored amount in the overlap key, the hidden
  transaction label's `int()`, the source oracle's refusal ID tape, and the
  gap-read and pairing templates' wall-clock audit stamp.
- [x] Round 5 and 8 importer changes, cross-check cases and payout range
  refusals, and round 5's report CSV writer rules for every report CSV export.
- [x] The rest of f823b4729's derived-valuation bound in Rust: metadata edits,
  history reverts, rate-cache auto-pricing and commercial link review.
- [x] Round 5 and 8 custody projection holds and retained price causes, CLN
  routing windows and the Lightning routing-window refusal, Electrum and
  Esplora history anchors, Electrum's UTXO phase, reused-UTXO confirmations
  and round 8's retained lot pricing check.
- [x] Main-sync fixtures that predate main: pairing services, export
  sequences, review effects and apply (their generators run against main
  again) and the review-case pages, regenerated by the cleanup round.
- [x] Main #679 (`remediation`, qualified-txid hints) and #684 (unpair
  returns the removed pair) in the transfers crate; `pairs.rs` compares them.
- [x] Python fixes no slice had ported, found by the regenerated vectors and
  the full suite: loopback-only privacy posture (b1ab8bfc3), unknown privacy
  counts (a17cc6b8c), stored-value overlap fingerprints (41978c2df),
  fractional source-funds amounts (0e8864e8b), the long_term desktop label
  (dc267d9e0), main #699's four-year period, #677's AI capital-gains read,
  Wasabi file batches (06ddfc545), Electrum graph and cache versions
  (1ec7e7da0, 10719a7d5) and BTCPay's string metadata identity (464f82094).
- [x] Refuse stale prebuilt Rust test binaries by their cargo dep-info
  (`tests/rust_fixture_binary.py`).

## Rust baseline triage

The 162 unowned failures of the 50c88d800 baseline, by cause.

- [x] Stale expectations, racy tests, and the Rust gaps it found: semantics
  staleness before maintained reads, pair review guidance, BTCPay metadata
  identity.
- [ ] After the cleanup branch merges, regenerate the transfer review
  vectors (cases, plans, apply, effects, inputs) on the merged tree.

## Rust backend R5 dependency review

The [dependency review](docs/reference/rust-shell.md#dependency-review-lwk-sshsig-and-http-plan-21-2026-11-04)
compared the Rust backend's hand-written code with plan 21's named crates.

- [x] Check where Python's Liquid behaviour comes from LWK: only Liquid sync;
  descriptors, addresses and transaction decoding come from embit, which the
  Rust port already follows. No LWK replacement is possible before native
  Liquid sync exists.
- [x] When porting Liquid sync, adopt `lwk_wollet` =0.18.0 (matching Python's
  `lwk`) with default features off, feed it through the `kassiber-net`
  Electrum client, and freeze Python `lwk` vectors for confidential and
  explicit outputs, non-L-BTC assets and wrong or missing blinding keys
  ([Rust Liquid sync](docs/reference/rust-liquid-sync.md)).
- [x] Port Python's negative-balance repair fetch (forced gap-500 rescan and
  its `negative_balance_rescan` outcome) for every prepared fetch, CLI and
  freshness batches ([wallet-sync gaps](docs/reference/rust-native-wallet-gaps.md#negative-balance-repair-r1-r3)).
- [x] Port the in-savepoint negative-balance rescan Python runs when a
  deficit appears only after applying a compatibility fetch (gap R2;
  [round 2](docs/reference/rust-native-wallet-gaps.md#c7-the-rescan-after-applying-r2)).
- [x] Port Python's compatibility Electrum observer (proxy, `.onion`,
  custom CA, address lists, trimmed and dependency-discovered descriptors)
  ([round 2](docs/reference/rust-native-wallet-gaps.md#native-chain-routes-round-2)).
- [x] Native Bitcoin Core RPC wallet sync (descriptor and address imports,
  `listsinceblock`/`listtransactions`, watch-only node wallets)
  ([round 2](docs/reference/rust-native-wallet-gaps.md#c6-bitcoin-core-rpc-wallets)).
- [x] Refuse mainnet backends on the other side of the 2026 BIP110 chain
  split before a sync, holdings check or connection test uses them
  ([chain split](docs/reference/backends.md#the-2026-chain-split)).
- [x] Find Bitcoin Core in its default folders on macOS and Windows, run the
  managed node on an existing data folder, and control it with `kassiber node`
  ([managed Bitcoin Core](docs/reference/backends.md#managed-bitcoin-core)).
- [ ] Extend the split check to chain-analysis acquisition, graph lookups, the
  Explorer API connection test and, if their APIs allow it, BTCPay servers.
- [ ] Core receipt input values (#957 CodeRabbit follow-ups; each fails
  closed, the receipt stays unvalued and unlinked): capture receipt names
  for Core address-list wallets too (`fetch.rs` passes an empty `Named`);
  keep a receipt whose `getrawtransaction` hit a transport timeout before the
  sync deadline retryable instead of `Prevouts::Unavailable`; count a txid
  two withdrawals name once per row in `fetch/core.rs`.
- [x] Unblind Liquid `ct(<view key>, ...)` wallets natively with embit's
  view-key derivation
  ([round 2](docs/reference/rust-native-wallet-gaps.md#c10-liquid-view-keys)).
- [x] Unblind fixed (non-ranged) Liquid branches with their own blinding key
  (Python round 14) and accept uncompressed view keys and legacy `{a,b}`
  sets natively ([round 2](docs/reference/rust-native-wallet-gaps.md#c10-liquid-view-keys)).
- [x] Route `mempool` and `liquid-esplora` backends natively as Esplora
  ([round 2](docs/reference/rust-native-wallet-gaps.md#c9-backend-kind-aliases)).
- [x] BTCPay, Bull Bitcoin, Samourai, file, silent-payment and Lightning
  sources and the market-rate freshness job sync natively
  ([sources gaps](docs/reference/rust-native-wallet-gaps.md#native-sources-round-2)).
- [x] Sync silent-payment wallets on Core RPC natively, never authoritative
  for an incomplete scan (Python round 14)
  ([round 2](docs/reference/rust-native-wallet-gaps.md#c11-silent-payments-on-core-rpc)).
- [x] Look up transaction graph references through Bitcoin Core natively
  (public lookup and background fill)
  ([round 2](docs/reference/rust-native-wallet-gaps.md#c12-core-rpc-graph-lookups)).
- [x] Port the CLI leaves the Rust binary still answered `not_implemented`:
  the journal reads, quarantine show/clear/resolve, `wallets identify`,
  `analyze-file`, `reveal-descriptor` and `maintenance purge-legacy-ledger`
  ([final CLI leaves](docs/reference/rust-shell.md#final-cli-leaves-r7)).
  Only `chat`, `chats` and `mcp serve`/`mcp call` stay feature-gated; a tree
  walk in `crates/kassiber/tests/binary.rs` runs every other leaf.
- [ ] Make every live regtest lane pass on the Rust binary. On a throwaway
  merge of native-gaps-2 sources + chain (2026-11-08), `fast`,
  `bitcoin-core`, `btcpay`, `lightning-business` and `boltz-liquid` passed
  under Rust and matched Python step by step (`silent-payments` runs only
  in-process tests; demo-full syncs a Frigate wallet through the CLI).
  `demo-full` passes under Rust on the integrated r10b tip at 4817a7167
  (2026-11-09). Still open: rerun the other lanes on that tip, and add a
  fast-lane CI job once the native sync gaps are on main.
- [x] Python reference fixes found by the Liquid port (r7-7): book explicit
  Liquid outputs, publish LWK outputs in outpoint order, key the prospective
  overlay by (txid, asset), and keep each observer's tip through
  `full_scan_checkpoint`; the native route matches all four.
- [x] Native Liquid compatibility routes (Esplora, proxy/Tor, custom CA,
  insecure TLS, custom timeout, separate change policies, trimmed
  descriptors) ([round 2](docs/reference/rust-native-wallet-gaps.md#c5-liquid-compatibility-observers)).
- [x] Evaluate `ureq` and `hyper` against `kassiber-net`'s HTTP client; keep
  the current client ([Rust HTTP client](docs/reference/rust-http-client.md)).
- [ ] Revisit the HTTP client if `ureq` stabilises its transport API without a
  built-in TCP connector or environment proxy, or if the backend adopts async
  I/O.
- [ ] From the hand-written-code survey: read Kraken ZIP archives and the
  Ledger XLSX container through the locked `zip` crate, share one UUIDv5
  helper (or `uuid`'s `v5`), and move the `zoneinfo` port to `jiff` with
  bundled tzdata under the existing vectors. The Electrum, SOCKS, PSBT and
  reference-compatible base64 code stays hand-written.

## Rust backend R5 Bitcoin wallet sync (CLI and no-refresh daemon registered)

- [x] Port the compatibility descriptor gap walker for Esplora and Electrum,
  with exact-action consent, cancellation, progress, loopback differential
  fixtures and killed scanning mutations. This helper has no product dispatch.
- [x] Add request-local Bitcoin protocol acquisition: Esplora pagination and
  pre/post stats; Electrum histories, raw transactions, prevouts and headers;
  exact satoshis and height/depth facts. Verify loopback preparation parity and
  acquisition mutations. No observer state, absence authority or persistence.
- [x] Add the inert observer-state/reuse kernel: Python-compatible BDK aggregate
  JSON, identity/version/epoch-bound snapshot reads, exact record fingerprints
  and closed graph/quantity provenance checks. This does not reconstruct or
  execute a BDK wallet or reuse protocol fetches; see the state checkpoint in
  `docs/reference/rust-shell.md`.
- [x] Execute native BDK wallet reconstruction/full/revealed-script sync and
  staged changeset merging using the Python-matching pure state crates. Fetch
  through Kassiber's gated clients; port compatibility checkpoint/fetch reuse.
  This is step 1 preparation, with no durable facts or product registration.
- [x] Prepare canonical BDK reorg/retraction decisions and complete, source-bound
  Esplora absence candidates (step 2), including stale-anchor rebuild, forced
  refresh height fences and point-of-agreement recovery. No durable apply.
- [x] Port pure Bitcoin normalized records and cross-observer composition,
  complete output-snapshot merging, structural provenance mappings and live-
  record retraction vetoes. This is preparation only; no product route or write.
- [x] Publish prepared Bitcoin descriptor-wallet fetches atomically: observer
  state, transaction insertion/merge/retraction, closed provenance, graph index,
  saved-report impacts, output inventory, policy coverage, wallet/freshness and
  journal staleness. Full normalized books match Python for ten fixtures and
  eight restart sequences on both protocols. The supported profile has one
  wallet; captured config, book scope and observer epochs are fenced. Additional
  wallets and unported repairs refuse. Failure injection compares logical rows;
  SQLCipher ciphertext can change after rollback in Python and Rust.
- [x] Assemble complete native prepared fetches, including output/coverage facts
  and named observer routes. Compare native preparation and full-book
  publication against Python on the 102-round fixture/restart/reviewed corpus.
  This preparation seam is shared by the registered CLI and no-refresh daemon
  services; see the native fetch handoff.
- [x] Connect native preparation/publication to shared CLI/daemon wallet and
  freshness services, retaining pre-egress refusal of unsupported shapes.
  The request-bound service and CLI route now exist; the hybrid runner checks
  saved capabilities in an inert admitted-book preflight before consent. The
  three daemon routes now serve admitted explicit no-refresh shapes, with
  product progress, controls, automatic graph follow-up and complete-book parity.
  Default refresh remains on Python pending native R4-13 journals.
  The shared pre-dispatch queue covers policy, state, recovery,
  single-flight/forced enqueue, cancellation controls, selected dispatch and
  workspace ordering. It grants no transport authority. See the queue checkpoint
  in `docs/reference/rust-shell.md` for the remaining default-refresh integration.
- [x] Port freshness source specifications and inert whole-request admission
  through `Book`, with foreground exclusion and selection/configuration
  revalidation. The admitted plan requires an explicit journal opt-out and
  refuses enabled unported sources before queue mutation or consent. This is
  shared by the registered no-refresh product routes and their live controls.
- [x] Execute admitted Bitcoin freshness jobs with retries/backoff, SQLite-busy
  rollback, private checkpoints, active-book/workspace aggregation and UI
  redaction. Verify terminal envelopes and complete logical books against
  Python with gated Electrum/Esplora fixtures. Product routes now use the same
  request progress, controls and graph handoff.
- [x] Connect native fetch progress and synchronous authority checks through
  discovery, BDK and compatibility acquisition. Match Python's active-book
  prefetch/workspace event ordering; check persisted cancellation, book and
  wallet/backend inputs between batches. Registered no-refresh product routes
  stream these events and arm graph follow-up after terminal flush.
- [x] Add the guarded daemon request runner with a dedicated connection,
  early/active cancellation, source controls, offline/revocation/replay fences
  and switch/lock/shutdown/EOF quiescence. Product dispatch retains whole-shape
  admission and the same lifecycle barriers.
- [x] Carry private successful-job graph grants through the guarded runner and
  publish them into a bounded mailbox after the terminal response is flushed.
  Preserve request cancellation, configuration checks and lifecycle discard.
- [x] Add the guarded connection-owning, stoppable graph worker and bounded native
  reference lookup, with grant revalidation, SQLCipher cleanup, unsolicited
  events and graph/lifecycle parity and mutation acceptance.
  Admitted product requests now arm it automatically after terminal flush.
- [x] Integrate automatic graph-worker startup with the native product
  request lifecycle, retaining the flushed-response barrier, source controls and
  complete product graph/event/restart/reviewed-book acceptance. Automatic
  arming and both source-control boundaries are verified through the guarded
  seam and registered no-refresh product acceptance.
- [x] Validate product argument shapes and protocol request IDs through the
  guarded adapter, with inert admitted-book selection for explicit no-refresh
  variants. Selection never opens or migrates a database and refuses defaults,
  unsupported sources and wallet sync's distinct direct-sync paths.
- [x] Register no-refresh shapes passing full envelope/event/table parity with
  zero served-shape fallbacks across the fixture/restart/reviewed-book corpus.
  Per-route native served-by counts are recorded in the latest Rust checkpoint.
- [x] Reject mismatched Electrum raw-transaction IDs in Python graph lookup
  (10719a7d5, cache schema version 2); native lookups read and write version 2.
  `test_reference_electrum_mismatched_transaction_repro_and_native_refusal`
  now pins both refusing.
- [x] Integrate the separate Python tip-cache fix and match it in Rust:
  Esplora/Electrum compatibility evidence refreshes after a changed or missing
  block-identity anchor even when script statistics, status and heights match.
  Retain validated Electrum graphs while refreshing header timestamps; rerun
  fixture, restart-sequence and reviewed-book preparation/publication parity.
- [x] Enable supported CLI `wallets sync` with complete live fixture, restart and
  reviewed-book comparisons on Electrum/Esplora and zero hybrid fallbacks.
- [x] Enable verified explicit no-refresh variants of `ui.wallets.sync`,
  `ui.freshness.run` and `ui.workspace.freshness.run` after inert whole-shape
  selection, full envelope/event/book parity and zero served-shape hybrid
  fallbacks. Keep unsupported Liquid, Core RPC, Lightning, Silent
  Payments and additional-wallet overlap on Python in the hybrid runner (Liquid
  LWK over Electrum is now native; its compatibility routes stay Python); direct
  native unsupported calls refuse without retrying.
- [ ] Enable default refresh after the native R4-13 `journals process` service
  is registered and adapted through the worker-owned freshness handler. Preserve
  wallet sync's separate follow-up, workspace/job ordering, journal summaries
  and assistant no-auto-pair authority; retain enabled unported rate refusals.
  The product checkpoint in `docs/reference/rust-shell.md` records the exact
  seams and required default-refresh proof. No Python journal bridge.

## Rust backend R5 secrets, backup and diagnostics

The [partial encryption checkpoint](docs/reference/rust-shell.md#encryption-service-checkpoint-r5-partial)
starts from `0d4fbc28`; the complete service slice remains open.

- [x] Port `secrets init`, `init-resume` and `verify`, preserving descriptor/TTY
  input, ownership exclusion, Python container formats and non-migrating reads.
  Verify empty-container publication with both runtimes and kill the named
  secret-handling/publication/rekey mutations.
- [x] Port the five remaining secrets leaves and the existing desktop
  rotation/revocation kinds, including native policy, stale guards and dotenv
  credential migration. See the [continuation](docs/reference/rust-shell.md#secrets-lifecycle-continuation-r5).
- [ ] Run the 29 gated disposable-bus/keyring scenarios and native platform/TTY
  acceptance; finish secrets dispositions and complete refusal/error parity.
- [ ] Port age `.kassiber` export/import and desktop preview/apply/cancel with
  archive safety mutations, both-runtime bundle round trips and publication
  interruption recovery. Export and staging-only import have a
  [partial checkpoint](docs/reference/rust-shell.md#backup-archive-checkpoint-r5-partial);
  [installation and shared restart recovery](docs/reference/rust-shell.md#backup-install-and-recovery-continuation-r5)
  are now ported. All four desktop kinds have a
  [native continuation](docs/reference/rust-shell.md#desktop-backup-continuation-r5),
  including scoped previews, cancellation and locked safe restore. Compressed
  archives, hardlink export and remaining archive/platform parity remain open.
- [x] Add [encrypted AI restore points](docs/reference/privacy-and-security.md#automatic-ai-restore-points)
  for chat and MCP writes, desktop preview and removal, and per-turn history
  with navigation to transaction edits.
- [x] Store managed attachments and import originals inside SQLCipher for
  encrypted projects. Verify legacy files before cleanup and preserve
  independent attachment identities. Show matching rows in transaction details.
- [ ] Stream oversized managed evidence and verify crash recovery, rotation,
  backup and deletion across platforms. Keep explicit exports portable.
- [x] Share verified attachment copies across compatible restore points, show
  total storage and retain recovery metadata before database migrations.
- [ ] Let a plaintext restore-point import resume after its process was killed
  (#1253 Codex P2). The installer's journal and staged files stay in the new
  project, whose emptiness check then refuses the retry. Until then recover
  into another empty project; the restore point itself is untouched.
- [ ] Consider attachment content hashes in a future backup format/product
  change. The current Python-compatible manifest records only file counts;
  this Rust port deliberately retains that behavior.
- [x] Port `diagnostics collect` and global `--diagnostics-out`, with ordered
  redaction fixtures, native runtime/stack provenance exceptions and planted
  privacy mutations. No diagnostics daemon kind exists in the reference.
- [ ] Port `maintenance purge-legacy-ledger` and the remaining desktop kinds;
  preserve RAM-only logging.
- [ ] Complete all slice dispositions and native-platform/TTY gates before
  accepting the slice.

## Rust backend R5 transaction evidence

The partial local evidence boundary
ports managed attachments and loan marks through both transports, plus 22 local
metadata CLI leaves and the desktop stale/history/revert kinds. Four BIP329
leaves and their three desktop kinds now cover local address/inventory matching,
label merges, pagination and all export modes; descriptor and complex input-graph
matching still refuse explicitly. Record pagination and append-only history
reverts and the grouped desktop metadata-update kind are implemented, including
exact pricing, review/tax validation and atomic audited edits. `transactions list`
now preserves observed CLI pages, scoped filters, sort/cursor bytes and unpaged
counts. Desktop list/search/extremes now preserve grouped custody rows, queue
status, signed display sorts, exact bounds and cursor pages. Desktop resolution
now preserves ID/alias selection, focused-leg principal and reviewed pair
fingerprints. Dashboard, graph, review context and ledger template remain
unported; transaction exports use the separate report service. Documents now cover
registration, transactionless evidence and prior-report archives, with stored
commercial matching/context reads. AI
projections stay Python. Progress and remaining work for this slice:

- [x] Correct the Python reference's lexical fractional timestamp bounds in
  a separate regression/fix commit, then update Rust transaction/record/history
  filters. Exact microsecond bounds have regression, parity and mutation evidence
  in the acceptance record.
- [x] Port desktop transaction list/search/extremes over stored journal/custody
  state, with raw JSONL parity and killed filter/order/count/page mutations.
- [x] Port commercial documents through the CLI and daemon, with stored
  matching, context reads, parity and mutation evidence in the acceptance record.
- [x] Port desktop transaction resolution with raw JSONL parity, unchanged
  112-table snapshots and named mutation kills.
- [ ] Port desktop dashboard/graph/review-context/template projections.
  Preserve the exact
  dependencies and remaining editor-smoke boundary in the acceptance record.
- [x] Complete descriptor/input-graph BIP329 matching
  ([sources gaps](docs/reference/rust-native-wallet-gaps.md#native-sources-round-2) S10).
- [ ] BIP329 standard-field surrogate/platform parity with the wallet
  lifecycle work.
- [ ] Complete the five loan tax-composition dispositions with the journal
  slice.
- [ ] Verify MIME inference against Windows registry overrides and native
  Windows/macOS attachment storage behavior.

## Rust backend R5 wallets and imports

- [x] Handle signed UTF-8 across transaction file readers, refuse colliding
  headings, read marked UTF-16 ledger tables strictly, accept Wasabi 2.8
  integer history seconds (#1110), and flag earlier BOM or Binance unit
  errors for [local review](docs/reference/imports.md#checking-older-files).

- [x] Port birthdays, watch-only Silent Payments config and desktop wallet listing;
  add successful-create wire/storage comparison, broader malformed-config vectors,
  native lifecycle disposition replacements and computation mutations. See
  [the checkpoint](docs/reference/rust-shell.md#wallet-lifecycle-remainder-checkpoint-r5).

- [x] Port import-run listing, rollback planning and confirmed deletion through
  the real CLI/daemon; retain profile/run selection, collateral disclosure,
  journal invalidation and SQLCipher compatibility. Port the rollback-scale
  tests and kill the selection/cascade/invalidation mutations.
- [x] Freeze synthetic Bitcoin/Liquid descriptor and wallet-material vectors;
  port local `wallets derive` and desktop descriptor preview, with native
  computation mutations. See the partial R5 descriptor checkpoint in plan 21.
- [x] Port generic CSV and Phoenix file imports with exact msat/time/deduplication,
  import-run/rollback and journal invalidation parity, reference book dumps and
  named mutation killers. See the file-ingestion checkpoint in plan 21.
- [x] Port generic JSON imports with CPython parsing/coercion, complete book-dump
  parity, SQLCipher refusals and named mutation killers. See the partial exchange
  importer checkpoint in plan 21.
- [x] Port River CSV imports with ordered header aliases, exact cash/BTC fee
  mapping, full book-dump/rollback parity and named mutation killers. See the
  batch-1 continuation in plan 21.
- [x] Port Bull/Bullbitcoin order files with profile-wide commercial matching,
  excluded full-mode reconciliation, complete book-dump/rollback parity and
  named mutation killers. See the Bull continuation in plan 21.
- [x] Port Coinfinity order files with reference-first/economic matching,
  excluded full-mode reconciliation, complete book-dump/rollback parity and
  named mutation killers. See the Coinfinity continuation in plan 21.
- [x] Port 21bitcoin active custodial ledger files with exact provider identities,
  legacy-flag cleanup, complete book-dump/rollback parity and named mutation
  killers. See the 21bitcoin continuation in plan 21.
- [x] Port Pocket/Pocketbitcoin evidence files and both CLI aliases with exact
  withdrawal pairing, complete book-dump/rollback parity and named mutation
  killers. See the Pocket continuation in plan 21.
- [x] Port Strike active custodial history with separate Lightning/chain
  identities, complete book-dump/rollback parity and named mutation killers.
  Complete exchange-file batch 1; see the final checkpoint in plan 21.
- [x] Port Ledger Live movement files with sanitized provenance, exact
  amounts/fees, complete book-dump/rollback parity and named mutation killers.
  See the partial batch-2a checkpoint in plan 21 and subsequent checkpoints below.
- [x] Port CoinTracking core/CLI with frozen files, full-book parity and named
  mutation coverage. See the CoinTracking checkpoint in plan 21.
- [x] Port Blockpit core/CLI with localized labels and optional column aliases,
  full-book/wire parity on SQLite and SQLCipher, transactional reconciliation
  and named mutation killers. See the Blockpit checkpoint in plan 21.
- [x] Port `wallets sync-kraken`, `sync-coinbase` and `sync-binance` with
  consent-bound signed reads, exact normalizer vectors, full-book parity on
  SQLite and SQLCipher, and named mutation killers. See
  [Rust exchange API sync](docs/reference/rust-exchange-sync.md).
- [x] Add the Rust-only, read-only Bitpanda API sync (`wallets sync-bitpanda`)
  with a write-scope refusal, structural BTC mapping that fails closed, a
  loopback fake of the documented shapes and every-table checks on SQLite and
  SQLCipher. See [Bitpanda](docs/reference/bitpanda.md).
- [x] Desktop setup and sync for the exchange APIs (Kraken, Coinbase, Binance,
  Bitpanda): key guide, explicit Test connection, CLI-identical create and
  Sync now, explained errors. See
  [exchange connections in the desktop](docs/reference/exchange-desktop.md).
- [ ] Bitpanda follow-ups: confirm the undocumented `operation_type` /
  `transaction_type` values and fee semantics against a real account, then
  widen the mapping.
- [x] Import Bitpanda's transaction history CSV (`wallets import-bitpanda`,
  Smart Import and the desktop). See
  [Bitpanda](docs/reference/bitpanda.md#csv-export).
- [ ] Bitpanda CSV follow-ups, each waiting for a real export from 2025 or
  later: a `Fee` on a buy or sell, a sale with withheld tax (`Tax Fiat`), the
  staking rows, and whether its `Transaction ID`s match the API's.
- [ ] Bitpanda CSV: an export that ends between the two rows of a move into
  staking holds the plain `transfer` for review. A later export with both rows
  skips the pair but leaves that held row; name it so it can be settled.
- [x] One [exchange contract](docs/reference/exchange-contract.md) for every
  exchange: a registry of exchanges replaces per-name dispatch, and the asset
  scope is a filter over each exchange's events. Bitpanda, Kraken and
  Coinbase read every asset (Coinbase every crypto account, in either scope);
  Binance's API reads BTC only (windowed BTC histories, BTC Convert orders,
  the spot BTC balance); its spot trades need the Transaction History CSV,
  which `wallets import-binance-history` imports for every asset. A `bitcoin`-scope Kraken wallet now books BTC Buy Crypto and BTC
  staking/earn rewards (owner decision 2026-11-18).
  Every sync reports `assets` (other coins as `unread` from a BTC-only
  reader) and `swap_pairs`, and an exchange that states its BTC balance
  reports both `provider_balance` and `reported_balance`.
- [x] Refuse incomplete or repeated Binance fiat pages, changing totals
  and responses that exceed the announced total.
- [x] Add the Rust-only Bitvavo API sync (`wallets sync-bitvavo`, View-only
  key, `/v2/account/history` plus the BTC spot balance as
  `reported_balance`) and transaction-history CSV import
  (`wallets import-bitvavo`) on one mapping with shared ids, altcoin and
  stablecoin refusals by name, desktop cards and named mutation killers. See
  [Bitvavo](docs/reference/bitvavo.md).
- [x] Bitvavo follows the wallet's `asset_scope` in the API and the CSV
  (skip tally by ticker in `assets`, crypto-quoted trades and Converts as
  paired swap legs, third-asset fees as fee-only rows; `bitcoin` scope
  refuses BTC-altcoin trades naming the scope command). See
  [Bitvavo](docs/reference/bitvavo.md#mapping).
- [x] Bitstamp follows the wallet's `asset_scope` in the API and the CSV
  (skip tally by ticker in `assets`, trades between two crypto assets as
  paired swap legs, a CSV third-asset fee as a fee-only row; `bitcoin` scope
  refuses BTC-altcoin trades naming the scope command). See
  [Bitstamp](docs/reference/bitstamp.md#mapping).
- [ ] Framework: a sub-second tie-break for same-second rows across import
  batches. Stored times are whole seconds and source positions cover one
  batch, so a later import's row precedes or follows an earlier one's by
  import order, not time. This changes journal ordering for every importer,
  so it needs a semantics bump. Bitvavo tags such rows
  `same-second-order-uncertain` meanwhile ([Bitvavo](docs/reference/bitvavo.md)).
- [x] Add the Rust-only Bitstamp API sync (`wallets sync-bitstamp`,
  `user_transactions` by `since_id` plus the BTC balance as
  `reported_balance`) and RFC 4180 CSV import (`wallets import-bitstamp`) on
  one mapping with shared ids; altcoin trades, third-asset fees and
  undocumented types refused by name. See [Bitstamp](docs/reference/bitstamp.md).
- [ ] Bitstamp follow-ups: confirm with a real account that the CSV `ID` is
  the API id, that a withdrawal's fee is charged on top and the API fee is in
  the trade's quote currency (also for crypto-quoted swaps); map further
  types (staking 25-27, unknown CSV types such as `Deposit reverted`) once a
  real export pins them. Confirm with a real account that a crypto
  transaction's withdrawal `amount` is the user transaction's amount plus
  its fee (rotki's pairing; otherwise no row learns its txid) and that the
  `User transactions` permission reads it.
- [ ] Kraken fee on a credit in BTC: a reward or deposit that charges its fee in
  BTC stores the gross amount as received (0.001 for 0.001 less 0.0002),
  where other assets store the net. Fix the shared BTC reading for every
  exchange that charges fees on credits, and for Blockpit's incoming amounts,
  with a test and a re-sync path.
- [ ] Kraken reversed funding: confirm with a real ledger that Kraken books
  a failed BTC withdrawal back as rotki reads it (its regression uses EUR);
  Kassiber already stores such a pair excluded.
- [ ] Bitvavo follow-ups: confirm with a real account that the CSV
  `Transaction ID` is the API `transactionId`, that the API withdrawal
  `sentAmount` excludes the fee and how trades state their quote amount
  (ambiguous API trades import unpriced until then);
  bundle the official SVG mark from the press kit; map further BTC types
  (`rebate`, `distribution`, `transfer`) once a real export pins them (they
  refuse the import until then); confirm with a real account that a
  `withdrawal_cancelled` credit returns the whole debit, that a deposit's
  `feesAmount` is the sender's network fee, and how the funding histories'
  `amount` and `timestamp` relate to the ledger row (the txid correlation
  accepts either amount reading within a day).
- [ ] Platform file imports take an unbound generic (`custom`) wallet again
  and refuse only another platform's wallet (owner, 2026-12-02); exchange
  API syncs still need a wallet of the exchange's kind. Decide whether a
  sync into a `custom` wallet bound to that exchange should be accepted
  too (docs/reference/imports.md#provider-wallet-kind).
- [ ] Update the in-product AI reference `crates/ai/skill_references/wallets-backends.md`
  for Bitvavo (cancelled withdrawals and transfers, funding-history txids)
  and Bitfinex (funding-wallet deposits and withdrawals, Lightning rows,
  equal withdrawal fees), with a golden update where one pins its text.
- [x] Add the Rust-only, read-only Bitfinex API sync (`wallets sync-bitfinex`,
  write-permission refusal, signed paged reads, the exchange and funding wallets' BTC as
  `reported_balance`) and Reports CSV/zip import (`wallets import-bitfinex`)
  on one mapping with shared ids, desktop cards and named mutation killers;
  slimmed 2026-11-14 to exact one-to-one ledger pairing with ambiguity,
  margin, derivatives, funding entries other than interest and paired
  transfers, and unknown ledger entries refused by name; withdrawals without
  ledger entries requested before the ledger's first entry keep their
  movement fee, tagged `bitfinex-fee-unchecked`. See
  [Bitfinex](docs/reference/bitfinex.md).
- [ ] Bitfinex follow-ups: confirm the ledger description grammars and that a
  withdrawal's `AMOUNT` excludes its fee against a real export (until then
  withdrawals older than the ledger keep the movement's fee, tagged);
  equal partial fills within 60 s refuse as ambiguous; a later import does
  not add a txid to a stored movement; confirm how a free internal payment
  to another Bitfinex user's deposit address appears in movements (rail,
  `TRANSACTION_ID`) and mark it off chain; no `same-second-order-uncertain`
  tagging yet; other crypto assets (a `crypto` asset scope is refused: the
  sync reads only the BTC ledger and movements, and the ledger cross-checks
  are BTC-only; both sources name what they leave out in `assets.next_step`).
- [x] Add the Rust-only Bitcoin.de API sync (`wallets sync-bitcoinde`, a key
  refused unless granted only reads; BTC statement plus BTC/EUR trades) and
  BTC statement CSV import (`wallets import-bitcoinde`) on one mapping,
  append-only and chained from zero; other coins and unmapped types refused
  by name. See [Bitcoin.de](docs/reference/bitcoinde.md).
- [ ] Bitcoin.de follow-ups: confirm with a real account that the API
  statement and the CSV give the same balances and times; other coins (a
  `crypto` asset scope is refused: the mapping chains the BTC balance, the
  sync reads only BTC endpoints, and an append-only bind per wallet cannot
  mix coins; the CSV names other-coin statements and rows it skips); a cross-process
  nonce lock if concurrent CLI and desktop syncs of one key turn out common
  (a refused nonce asks to sync again meanwhile).
- [x] Read CoinTracking's and Blockpit's fees as each tool's help defines them
  ([fees in these exports](docs/reference/imports.md#fees-in-these-exports)), in
  the importers, the comparison and the exports.
- [x] Compare a CoinTracking or Blockpit export with the book in every crypto
  asset ([opt-in](docs/reference/imports.md#other-crypto-assets-in-the-comparison),
  #1060).
- [ ] Run the tax tools' reconciliation after a descriptor or xpub sync too, as
  [imports](docs/reference/imports.md#reconciliation-with-descriptor-wallets)
  says. Today only an import runs it, so a CoinTracking or Blockpit row without
  an id keeps counting beside the same payment a later sync finds.
- [ ] Confirm with a real CoinTracking export whether it writes the site's
  numbered codes (`SOL2`, `DOT2`, `UNI2`). Then map them once in the
  CoinTracking reader, so import and comparison agree.
- [ ] Read the Bitcoin comparison through the importer in its `bitcoin` scope
  and delete the second reader (`normalize` in `cross_check_csv.rs`, about 350
  lines). It changes messages in frozen goldens, so it needs owner approval.
  It also ends a wrong value there: a Bitcoin fee on another coin's trade
  takes that coin's Sell Value.
- [ ] Confirm both fee readings with a real CoinTracking and a real Blockpit
  export, and decide whether opening a book should repair or hold earlier
  CoinTracking imports, as it does for Ledger Live and Phoenix sends. Today
  importing the export again repairs them.
- [ ] Dedicated importers on the implicit fee-on-top default: River,
  21bitcoin, Coinfinity, the Bull wallet CSV and the exchange contract's
  `push` store a send's fee with `amount_includes_fee` absent. Confirm each
  export's reading on chain, as Strike's was, and state it explicitly.
- [ ] Fee-convention hint from the chain: when the exchange txid matcher's
  withdrawal shape holds but the principals differ, and the owned outputs
  equal the amount less the fee (or the amount for a fee-inclusive row), add
  "the receipt matches the other fee reading" as detail on the
  `recorded_transfer_authority_conflict` hold (positive fee, a unique
  withdrawal, the complete owned-output sum, any named destination agreeing).
  Advisory only: never rewrite the observation or add a report block. The
  Lightning payment-hash equivalent stays a suggestion (a routing fee and a
  receiver deduction can coincide).
- [ ] The invalid `amount_includes_fee` cell hint still says "leave the column
  blank for false"; a blank cell now falls back to the file's
  `--amount-includes-fee` statement. The text is pinned by the frozen Python
  import vectors, so reword it with a reviewed vector rewrite.
- [ ] Tell the assistant in
  `crates/ai/skill_references/wallets-backends.md` (after
  `transfers_only_confirmed`) to ask about `fee_convention_unconfirmed` /
  `fee_convention_unstated` and pass `amount_includes_fee`, never guessing.
  Until then the blocker's hint carries it.
- [ ] A generic JSON row with its own `amount_includes_fee` and a supplied
  `raw_json` object that does not repeat it stores no trace of the explicit
  reading, so a re-import with the opposite own value can flip it (Codex on
  #953). Stamping the row's own statement changes stored bytes the frozen
  Python import vectors pin (BTCPay, Ledger Live, generic rows), so it waits
  for a reviewed vector rewrite.
- [ ] A legacy send (old default, no statement) re-imported unchanged with
  `--amount-includes-fee false` does not store the statement (`merge` writes
  no raw payload without field updates, and the stamp is not a learned
  marker), so a later `true` still repairs it (Codex on #953). Persist a newly
  supplied statement on unchanged rows.
- [ ] Strike fee-inclusive repair on open: Strike sends and sales with a
  `Fee BTC` are stored fee-inclusive since 2026-12-05, but rows an earlier
  build stored are repaired only when the export is imported again (which
  also moves an executed target order stored as its reservation to the
  execution, and proves rows from before import runs by their raw record,
  `fee_reading::record_of`). Extend `kassiber_store::fee_reading::classify`
  with a Strike source under a new migration id (the raw record reproduces
  `Amount BTC` and `Fee BTC`), holding rows a review anchors as
  `fee_reading_needs_reimport`. Cancelled target orders an earlier build
  stored as a sale and a receive, and open ones it stored as a sale, stay
  until the owner excludes them; detect and hold them in the same pass.
- [ ] Strike Lightning identity repair: a payment to a Lightning address or
  LNURL with a `Transaction Hash` is read as a Lightning payment since #960
  (identity `strike:<Reference>`, the hash as its payment hash). A row an
  earlier build stored under the hash as a chain txid no longer matches by
  fingerprint or id, so re-importing the export refuses it as re-identified
  and asks to skip (keeping the old chain identity) or import a second row.
  Add an importer-authored identity repair like `fee_inclusive_repair`
  (same Reference, the stored txid equal to the new payment hash) that
  moves the stored row to the corrected identity, with an upgrade re-import
  regression (Codex on #960).
- [ ] Strike balance check: `GET /v1/balances` (`partner.balances.read`) as
  an `api` balance checkpoint against the CSV-imported wallet (BTC `total`
  plus `stacks`), user-triggered only. The API cannot replace the export (no
  payment or currency-exchange listing).
- [x] Add the Rust-only Coinos API sync (`wallets sync-coinos`, the
  read-only token checked locally before any request, every payment a BTC
  deposit or withdrawal with its rail; the main token refused). See
  [Coinos](docs/reference/coinos.md).
- [x] Link Coinos Lightning payments by payment hash: the exchange
  contract's optional payment hash, a send's decoded from its bolt11 (BOLT12
  and keysend sends from their preimage), the sync's rows trusted as
  `coinos_api` provenance. See [Coinos](docs/reference/coinos.md#lightning-payment-hashes).
- [ ] Coinos follow-ups:
  - `completeness.rs` lists `coinos` in `CUSTODIAL_EXPORT_KINDS`, so a
    Coinos wallet without a backend reads as covered by an exchange export,
    though no file imports into it; show it as needing its API sync.
  - Two platforms' Lightning rows naming one payment hash (a Strike
    withdrawal paying a Coinos invoice) are only a `transfers suggest`
    candidate; decide whether platform-to-platform payments should link
    automatically like platform-to-wallet ones.
  - Decode BOLT12 invoices (`lni1…`) for their payment hash and chain, so a
    BOLT12 send without a preimage still links and its network is checked.
  - [x] C: merchant evidence: Coinos invoices (amounts, tip, status, POS
    items, the fiat price derived from the rate, plain-text memo and the
    payments that paid them) in the opt-in, source-neutral
    `merchant_evidence` tables, read by `wallets merchant-evidence`
    ([merchant invoices](docs/reference/coinos.md#merchant-invoices)).
  - Merchant evidence follow-ups: move BTCPay's invoices from
    `btcpay_provenance_records` (and the `commercial_links` that point at
    them) into `merchant_evidence` without a semantics bump; show the
    records for a transaction in the desktop's transaction detail and the
    daemon's `ui.transactions.commercial_context`, and give the assistant a
    redacted read behind the usual plan/consent gates (memos are personal
    data); let a network partition carry them instead of refusing; show
    `merchant_evidence.warnings` (skipped invoices, ambiguous links, an
    unreadable invoice list) on the desktop's exchange sync card.
  - [x] D: one BTCPay-style Coinos setup in the desktop (token, v3 export,
    Savings key, counterparts; `ui.connections.coinos.*`) replacing the two
    minimal catalog entries ([desktop setup](docs/reference/coinos.md#desktop-setup)).
  - Confirm ecash, fund, reconcile and BOLT12 payments with real records
    (regtest covered every other type); decide whether an on-chain send
    Coinos lists before it confirms needs a later check for replacement.
  - A replay bundle pseudonymizes a Coinos row's `raw_json.type`
    (`bitcoin` is not a platform type `platform_type` keeps), so a bound
    Coinos withdrawal that links by amount and time on the book stops
    linking on the projection and the export refuses as
    `replay_bundle_unfaithful`; keep Coinos's discriminator and add
    projection coverage (CodeRabbit on #968).
  - Desktop: the create's re-read of a checked coinos v3 export is bound to
    its preview token, but the import after it reads the file again, as a
    file wallet's first import does after its asset preview; bind that
    import too if file wallets ever carry the token into `ui.wallets.sync`.
  - Payment method: the transaction lists' payment-method projections
    (`transactions/src/listing.rs`, `transactions/src/desktop/sql.rs`) do
    not know the `coinos` kind, so Coinos Lightning, internal and ecash rows
    show as On-chain and the Exchange filter misses them; classify Coinos
    rows by their `raw_json.type` (Codex on #968).
- [ ] Numo point of sale and Cashu ecash ([backends](docs/reference/backends.md#cashu-ecash)):
  - [x] Book BTCPay's `CASHU` payments, or keep them as provenance where the
    store's Lightning wallet already receives them.
  - Check the Cashu plugin against a live regtest BTCPay with a test mint;
    the rules follow its source.
  - [x] Price a sale of items at the rate in its Numo basket (owner,
    2026-12-23), and keep ecash tokens out of imported rows, logs and AI text.
  - Refuse or clean an attachment that holds an ecash token; attached files
    are stored as they are.
  - Offer to remove tokens an earlier build already stored with an imported
    row.
  - Scope a payment ledger's records to its BTCPay server, not the store ID
    alone (CodeRabbit on #1176; two servers would need the same random ID).
  - Import Numo's own export for a phone used without BTCPay. Today's CSV
    (v1.11) lists expired sales as completed, shows card sales in sats that
    were never received and omits withdrawal fees.
  - Keep card sales as merchant records only, never as bitcoin rows; Stripe
    payments carry `numo_payment_id` for matching fees and payouts later.
- [ ] Exchange backends: pin a self-signed certificate (the chain backends'
  confirmed trust-on-first-use `certificate`) for a self-hosted server such
  as Coinos; until then plain `http://` to another machine is refused and
  `https://` needs system trust ([privacy and security](docs/reference/privacy-and-security.md)).
- [ ] Exchange plain-HTTP guard: move the `tor_proxy` parsing into one
  `kassiber_net` function that both `plain_http_hop` and the chain
  transport's `parse_proxy` call (today the guard mirrors the `HOST:PORT` →
  `socks5h://` rule and tests pin the agreement), and run the allowed routes
  through the sync `run` as well as the desktop check (PR #990 review).
- [x] Save the exchange backend and create or attach its wallet in one
  transaction. A failed first sync can resume from the saved wallet.
- [x] Keep provider response bodies out of shared exchange HTTP errors.
  Return the status and classify known failures in the adapter.
- [ ] Exchange contract follow-ups: bring Bull Bitcoin, Coinfinity, Pocket,
  River, Strike and 21bitcoin onto the [exchange contract](docs/reference/exchange-contract.md)
  where they are exchange-shaped (they keep their Python-pinned identities and
  evidence matching for now); Kraken and Coinbase export parsers (a
  parser-only job on the contract); fold Bitstamp's and Bitpanda's trade
  shaping into one shared trade shaper with Bitvavo's; replace the legacy
  underscore keys (`_tax_platform_row_identity`, `_match_existing_ignore_fee`,
  `_exchange_evidence_match_by_economics`) with typed fields where no stored
  identity moves.
- [ ] Move the sync's recognition of Binance rows stored under their txid
  (`exchange_api::stored_ids`, the one caller that matches an exchange's
  name) into a `Descriptor` hook, so the exchange contract holds it
  ([exchange contract](docs/reference/exchange-contract.md)).
- [ ] Read Binance's funding export (Deposit/Withdraw history: `Network`,
  `Amount`, `Fee`, `Address`, `TXID`) beside the Transaction History CSV, so
  a statement deposit or withdrawal with a plain remark gets its rail,
  principal and fee instead of being read as an on-chain movement
  ([imports](docs/reference/imports.md#binance-transaction-history-csv)).
- [ ] Exchange error display: a very short request credential (a one- to
  three-character proxy password) is withheld wherever it occurs, Kassiber's
  own message text included, which garbles the error; consider refusing such
  short proxy passwords at backend setup instead.
- [x] Port Binance supplemental autoinvest/dividend core/CLI ingestion with
  frozen Python files, SQLite/SQLCipher full-book/wire parity, commercial
  coordination, reference-bug repros and named mutation killers. See the
  Binance checkpoint in plan 21.
- [x] Port BTCPay CSV/JSON files at core/CLI level with frozen Python files,
  SQLite/SQLCipher full-book/wire parity, notes/tags, reference-bug reproduction
  and named mutation killers. See the BTCPay checkpoint in plan 21.
- [x] Port generic-ledger core/CLI ingestion and dry-run previews with frozen
  Python CSV/TSV/XLSX files, SQLite/SQLCipher wire/full-book parity, bounded
  ZIP/XML reads, reference-bug repros and named mutation killers. See the
  generic-ledger checkpoint in plan 21.
- [x] Port Wasabi sanitized bundle core/CLI ingestion with frozen Python files,
  safe metadata/inventory, SQLite/SQLCipher full-book/wire parity, transactional
  privacy review, retained reference-bug repros and named mutation killers.
  See the Wasabi checkpoint in plan 21.
- [x] Port Samourai public source-set core/CLI ingestion with frozen files,
  SQLite/SQLCipher raw-wire/full-book parity, source-group coordination,
  retained reference-bug repros and named mutation killers. See the Samourai
  checkpoint in plan 21.
- [x] Port the unregistered reviewed-document core: frozen OCR/review vectors,
  source-digest binding, managed attachments, SQLite/SQLCipher full-book and core
  response comparisons, rollback and named mutation killers. See the partial
  [document checkpoint](docs/reference/rust-shell.md#reviewed-document-core-r5-partial).
- [x] Add unregistered document provider discovery/OCR through `kassiber-net`,
  with exact-action consent, local-only policy and Python offline/no-egress
  fencing. See the [provider checkpoint](docs/reference/rust-shell.md#document-provider-transport-checkpoint-r5-partial).
- [x] Add Python-compatible Poppler PDF preparation for OCR, including page
  selection, bounded images, timeouts and cleanup. Retain and justify the native
  database-error redaction and managed-digest cleanup privacy deviations.
- [x] Finish document ingestion at core/CLI level: interactive CLI review, native
  registration and CLI wire/full-book/zero-fallback acceptance.
  R6 AI tool projections stay Python. An attachment grants neither ownership
  nor tax facts.
- [x] Port desktop local identification, the uploaded-ledger preview and
  consent-bound script-type detection with raw-JSONL/all-table parity, a
  no-traffic regression and named mutation killers. See
  [desktop wallet onboarding](docs/reference/rust-shell.md#desktop-wallet-onboarding-r5).
- [x] Port on-chain identification with streamed progress, Python's
  cancellation registry and consent-bound lookups, compared step by step
  against loopback Esplora/Electrum fixtures.
- [x] Complete the [shared file-import daemon parity follow-up](docs/reference/rust-shell.md#shared-file-import-daemon-parity):
  native desktop imports with the local journal step, Samourai source sets and
  file analysis, with raw-JSONL/all-table parity.
- [x] Port desktop document staging, local-OCR previews and reviewed imports
  with daemon-held grants and raw-JSONL/all-table/provider-request parity.
- [x] Port the desktop descriptor reveal with Python's fresh-authentication
  guard and pasteable-material projection.
- [ ] Port document staging into review cases (`review_case_id`), including
  source-funds evidence; it answers `not_implemented` until then.
- [x] Port the Bull Bitcoin wallet-history importer (`bullbitcoin_wallet_csv`)
  with the per-wallet network filter
  ([connections](docs/reference/rust-shell.md#bull-bitcoin-wallet)).
- [ ] Port the remaining wallet commands after file-ingestion acceptance,
  including individual file importers with exact msat/time/deduplication
  parity and mutation entries.
  Complete malformed descriptor/preflight error parity beyond the frozen cases.
  Keep unsupported commands disabled.

## Rust backend R5 reports

- [x] Include the exporting backend version alongside the optional short
  commit in report footers, workbook properties and bundle manifests.
- [x] Support detached file and folder comparison codes for every country
  and export type in the experimental native and web verifiers.
- [x] Save a [check code](docs/reference/report-design.md#check-codes) beside
  every report export automatically, from the CLI, the desktop and AI tools.
- [x] Add an export-only comparison page to report PDFs and compare it
  locally from Reports, the browser or a downloaded offline copy.
- [x] Add [Kassiber Proof](docs/reference/kassiber-proof.md) to tax reports and
  source-of-funds PDFs: made and checked on the user's own computer, in a
  separate program, with programs the release key signs.
- [x] Prove the figures of the tax form itself: Austria's E 1kv for one year,
  and Germany's Anlage SO in the full report.
- [ ] Replace what the sender claims by evidence, in this order (owner,
  2026-12-25, after a second agent's vibe check):
  1. [x] [Coins held since before a day](docs/reference/kassiber-proof.md#coins-held-since-before-a-day),
     signed by the wallets on the path. Still missing: multisig and Taproot
     wallets, BIP 322 signatures, and wallets that sync without a stored
     history. Ask Austrian exchanges whether they accept it.
  2. Trades: emails an exchange signs (DKIM) and signed PDFs, checked against a
     bundled list of keys. CSV exports are not signed. Find out which exchanges
     sign something usable.
  3. Name the SHA-256 of each imported exchange file (`file_sha256`), so a
     recipient can ask for that file.
  4. Answer a recipient's question "is this address part of it?" with a proof.

  Left out on purpose: how many entries are in the blockchain. Trades on an
  exchange never are, so honest users would look suspect, and dust would raise
  the number.
- [ ] Prove the forms of other countries, and an E 1kv workbook or CSV export.
- [ ] Add a Stop button to a running proof. Locking or quitting stops it.
- [ ] Offer proofs of a single tax year and chain the years, so a later report
  builds on the closing lots of the one before (wanted by the owner, 2026-12-25).
- [ ] Give the tax program binary input. Reading JSON is a quarter of its steps,
  and a German book with fees reaches the limit at about 230 entries.
- [ ] Prove a source of funds with Esplora and Bitcoin Core backends too.
- [ ] Keep copies of the other sources the proof programs are built from:
  a16z's arkworks fork, ZeroOS with its musl archive, `reth`, and the
  submodules. Jolt and Akita are [mirrored](docs/reference/kassiber-proof.md#building).
- [ ] Decide how to withdraw an approved proof program with a fault: a list of
  refused hashes in new checkers, or a new version.
- [ ] Follow a reviewed link when the receipt itself spends the linked payment.
  Today the path then starts there, so it shows a later year than it could.
- [ ] Lock at once while a proof waits for a server that does not answer. It can
  take until that request times out (27 seconds measured).
- [ ] Refuse a proof with unused bytes in it (up to 1.9 MB can hide there), and
  keep the private ledger out of a core dump of `kassiber-proof`.
- [ ] Put the hash of the browser checker into the signed release, so anyone
  can compare what kassiber.app serves.
- [ ] Commission an outside audit of the proof system and the two programs
  before calling the proofs anything but experimental.

The [report-read boundaries](docs/plan/21-rust-backend.md#r5-reports-first-read-boundary-partial)
read Python-produced journals through shared native CLI and desktop services.
The export continuations retain explicit saved/filed markers where Python
registers them; exit-tax preserves its reference no-registration boundary.

- [x] Port live summary, gains, balance sheet, wallet holdings and saved/filed
  snapshot listing, retaining readiness gates and exact JSON/table/plain output.
- [x] Port tax summary and Austrian E1kv/tax-summary reads, including
  Vienna-year boundaries, cent rounding, Kennzahlen, Alt/Neu sections and
  quarantine disclosure; port the desktop tax-summary kind.
- [x] Port the complete stored journal-entry listing with signed msat and
  deterministic split-row ordering.
- [x] Port CSV projections for the ten report reads and atomic `--output`
  publication, with FIFO/HIFO/Austrian byte parity and killed mutations.
- [x] Port exit-tax reads and XLSX through native CLI/desktop services, preserving
  estimate disclosures, exact workbook content and all database tables. The
  [exit-tax checkpoint](docs/reference/rust-shell.md#exit-tax-service-checkpoint-r5-fourteenth-reports-continuation-partial)
  records the corrected round-6/6b/6c/6d mirror, native reviewer matrix and
  version-2 journal migration; valuation snapshot registration remains separate.
- [x] Port historical balance/holdings reads and the desktop balance-history
  kind with native parity and killed mutations.
- [x] Reduce Rust read startup and report scaling costs without changing schema,
  admission checks or output bytes.
- [ ] Port individual snapshot lookup and amendment-review state when process
  callers exist and the stack includes phase 5; preserve append-only history.
- [x] Port retained compact/legacy capital-gain explanations through the native
  CLI and daemon, with exact reconciliation, custody bounds, full-table parity
  and named mutation tests.
- [ ] Finish desktop gains daemon journal-refresh parity and registration. Its
  native core projection is verified; Python rebuilt stale journals before
  serving the kind, so registration waits for the accepted native R4 producer.
  See the [partial gain checkpoint](docs/reference/rust-shell.md#gain-explanation-checkpoint-r5-fifteenth-reports-continuation-partial).
- [x] Port cross-check reads and workbooks through native CLI/desktop services,
  retaining diagnostic stale-journal behavior and Python reference quirks.
  Compare openpyxl content, response bytes and all 112 tables with zero hybrid
  fallbacks and named mutation kills; cross-check creates no saved snapshot.
- [x] Port live Lightning profitability reads and CSV through the shared native
  CLI/daemon service, with exact-action consent, current book/config checks,
  reference quirks, product wire/CSV/all-112-table comparisons and zero fallbacks.
  The [product checkpoint](docs/reference/rust-shell.md#lightning-profitability-product-wiring-r5)
  records non-zero served-by counts; node-snapshot/backend-test routes and AI
  projections remain separately scoped.
- [ ] Finish the remaining report read inventory and desktop kinds, including
  remaining non-PDF source funds (Privacy Mirror is registered). The reviewed
  commercial subledger CLI read and its CSV export run natively, with
  reference vectors, killed mutations and hybrid routing proof.
- [x] Port configuration privacy hygiene through the native service, CLI and
  daemon, retaining count-only disclosure, local header inspection, stored
  freshness and Python endpoint/provider classification. The accepted corpus
  compares exact wire output and all 112 tables with zero in-scope hybrid
  fallback; see the
  [privacy checkpoint](docs/reference/rust-shell.md#privacy-hygiene-checkpoint-r5-reports-privacy-partial).
- [x] Close the configuration hygiene corrupt-marker daemon diagnostic gap
  under plan 21's native diagnostic contract: unhandled debug strings are empty,
  typed errors retain null, and every non-debug response byte matches Python.
  Six sessions cover all three markers with and without `--debug`, preserving
  all 112 tables with zero fallbacks; see the
  [diagnostic checkpoint](docs/reference/rust-shell.md#corrupt-marker-daemon-diagnostics-r5-privacy-continuation).
- [x] Port Privacy Mirror through the shared observation index, public-observer
  analytics, conditional entropy and process-bound redaction, and register its
  CLI/daemon reads; see the [audit and Mirror port](docs/reference/rust-audit-mirror.md).
- [x] Compare [private Bitcoin origins](docs/reference/private-origins.md)
  offline in Privacy Mirror and replay snapshot-bound reviews on the CLI.
- [x] Port the audit package export (`ui.reports.export_audit_package`) with
  staged publication and enable the assistant's PDF, bundle and audit-package
  export targets; see the [audit and Mirror port](docs/reference/rust-audit-mirror.md).
- [ ] Re-anchor four mutation entries whose `find` text no longer occurs (already
  stale before the audit and Mirror port): `exit-managed-native` and
  `sof-coverage-daemon-registration` in `crates/reports/scripts/mutations.json`,
  `psbt-transport-daemon-registration` in
  `crates/reports/scripts/psbt_transport_mutations.json` and
  `routing-current-offline` in `crates/wallets/scripts/routing_mutations.json`.
- [x] Port stored source-funds source/link/case/recipient listings and paginated
  desktop evidence listing, preserving full editor metadata, frozen case
  recipient fields and unchanged accounting state. This is a partial boundary;
  see the [stored-list checkpoint](docs/reference/rust-shell.md#source-funds-stored-list-checkpoint-r5-partial).
- [x] Accept source-funds internal-error diagnostics under plan 21's honest
  native-stack contract: native debug strings are empty for uncaught failures
  and null for typed refusals; both former xfail witnesses pass with every
  non-debug response byte, all 112 tables and native routing checked. The
  [diagnostic checkpoint](docs/reference/rust-shell.md#source-funds-native-diagnostic-checkpoint-r5-partial)
  records 239 passing parity tests, zero fallbacks and five new mutation kills.
- [x] Preserve source-funds internal-error diagnostics under the approved honest
  native contract: identical non-debug bytes, empty native debug strings where
  Python supplies traceback text, and null in the same remaining cases. Pin
  CLI/daemon behavior, redaction, rollback and both database bindings; see the
  [diagnostics checkpoint](docs/reference/rust-shell.md#source-funds-diagnostic-wire-checkpoint-r5-partial).
- [x] Port source creation and managed-id source evidence association through
  the native service, CLI and daemon, with complete helper envelopes, all 112
  tables, file/hash invariance and late rollback on SQLite and SQLCipher.
  This boundary added two CLI leaves and two source-funds daemon kinds;
  11 CLI mutation calls and ten daemon mutation requests are verified with zero
  fallback. See the [partial source mutation checkpoint](docs/reference/rust-shell.md#source-funds-source-mutation-checkpoint-r5-partial).
- [x] Record source mutation AI execution, consent and once-only admission as
  Python-owned under the owner's R6 decision. AI tools call the Python service
  directly; native CLI/daemon acceptance does not claim native AI execution.
- [x] Port recipient create/update/soft-delete through the shared native
  service, CLI and daemon. Preserve scoped exact references, partial updates,
  frozen case history and binding-specific constraint errors. Compare full
  envelopes, all 112 tables and unchanged file hashes, with late rollback on
  both bindings and zero transport fallbacks. The inventory is 162 native CLI
  leaves and ten source-funds daemon kinds; Python exposes no recipient AI tools.
  See the [recipient checkpoint](docs/reference/rust-shell.md#source-funds-recipient-mutation-checkpoint-r5-partial).
- [x] Complete the source-funds snapshot-bound report producer, disclosure,
  custody/structural-lineage checks, recipients, explorer references, findings,
  SVG diagrams and text output on `t3code/r5-sof-reads-4`; see the
  [producer checkpoint](docs/reference/rust-shell.md#source-funds-report-producer-checkpoint-r5-partial).
  CLI reports without case saving and daemon previews route natively.
  Retain the known Python privacy-boundary fee-attribution bug for parity.
  Native tied-flow ordering is deterministic and compared with measured Python
  seed variants, without normalizing the output bytes.
- [x] Port source-funds review-context/request-input with fingerprint-bound
  advisory handoffs, bounded inspection and current bulk eligibility; see the
  [review checkpoint](docs/reference/rust-shell.md#source-funds-review-and-input-checkpoint-r5-partial).
- [x] Port historical inbound source-funds coverage through the shared native
  report gates, preserving exact totals, caps and error families; see the
  [coverage checkpoint](docs/reference/rust-shell.md#source-funds-coverage-checkpoint-r5-partial).
- [x] Port `source-funds suggest --dry-run` with local candidate ordering,
  existing-link vetoes and rollback; see the
  [suggestion checkpoint](docs/reference/rust-shell.md#source-funds-suggestion-preview-checkpoint-r5-partial).
- [x] Port link creation, review and managed-id evidence association through
  the shared native service, CLI and daemon, preserving exact stored msat,
  stale-review preconditions, explicit allocation policy and scoped evidence.
  Compare all 112 tables and attachment hashes on SQLite and SQLCipher, prove
  late rollback and zero transport fallback, and kill named mutations. See the
  [link checkpoint](docs/reference/rust-shell.md#source-funds-link-mutation-checkpoint-r5-partial).
- [x] Port deterministic source-funds batch review through CLI and daemon.
  Revalidate scoped selections under write admission, preserve CLI dry runs,
  compare all 112 tables and attachment hashes on SQLite/SQLCipher, prove late
  rollback and zero transport fallback, and kill named mutations. AI admission
  remains Python-owned under R6.
- [x] Port complete source-funds report/SVG case saving through CLI and daemon,
  including native daemon inspection fingerprints, frozen recipient/external
  fields, same-lock revalidation, all 112 tables, attachment hashes and late
  rollback on SQLite/SQLCipher, zero fallbacks and named mutation kills.
  See the [case-save checkpoint](docs/reference/rust-shell.md#source-funds-case-save-checkpoint-r5-partial).
- [x] Port persisted source-funds suggest/assemble with separate suggestion and
  review commits inside each pass, frozen inputs and SQLite/SQLCipher rollback.
  Verify complete envelopes, all 112 tables, attachment hashes, late failure,
  zero fallbacks and named mutation kills; see the
  [persisted-pass checkpoint](docs/reference/rust-shell.md#source-funds-persisted-pass-checkpoint-r5).
- [x] Keep AI case saving, consent and once-only execution Python-owned under
  the owner's R6 scope decision. The tool executor invokes Python's scoped
  service directly, preserving frozen book binding, redaction and reviewed
  fingerprints without adding a native AI loop.
- [x] Audit every source-funds CLI command and daemon kind: nineteen native CLI
  leaves and 21 native daemon kinds have zero fallbacks; PDF-containing exports
  and AI tools are explicitly Python-owned.
- [x] Port the shared public transaction-feature extractor, closed cache
  sanitizer and evidence-bound rule evaluator as a local native prerequisite.
  Frozen Python vectors and named mutations cover script-bound signature
  categories, signed versions, locks, exact amounts and collaboration exclusions.
  Mirror delivery remains separate from this shared prerequisite; see the [feature checkpoint](docs/reference/rust-shell.md#public-feature-primitives-r5-privacy-continuation-partial).
- [x] Port the separate legacy hygiene scorer with Python-derived vectors for
  every scoring rule, exact amounts, complete 112-table reads and named killed
  mutations; see the [scorer prerequisite](docs/reference/rust-shell.md#legacy-hygiene-scorer-prerequisite-r5-privacy-legacy-partial).
- [x] Accept and register its existing `ui.privacy_hygiene.snapshot` through the
  CLI-launched daemon, with non-zero native served-by counts and zero fallbacks.
  Preserve the distinct `reports privacy-hygiene` configuration CLI; add no command.
  See the [daemon acceptance](docs/reference/rust-shell.md#legacy-hygiene-daemon-acceptance-r5-privacy-legacy).
- [x] Port the shared bounded PSBT v0/v2 parser, supplied-UTXO/script validation,
  required-locktime resolution and redacted public analysis as a native
  prerequisite. The transient script-bearing inventory adapter is local-only.
  Frozen Python vectors, complete 112-table reads and named mutations verify
  this prerequisite boundary. The native report and its product transports are
  completed below. See the
  [PSBT parser checkpoint](docs/reference/rust-shell.md#psbt-parser-prerequisite-r5-privacy-psbt-partial).
- [x] Port reduced PSBT input/output inventory matching, observer-only component
  deltas, adversary scenarios and report scope redaction over an admitted graph
  baseline. Keep the scope and baseline callback in one SQLite read snapshot.
  The completed historical graph and registered product transports build on
  this prerequisite below. See the
  [overlay checkpoint](docs/reference/rust-shell.md#psbt-inventorylinkage-overlay-prerequisite-r5-privacy-psbt-partial).
- [x] Add native PSBT baseline capture for the bounded inventory-only domain,
  with explicit source admission and no injected graph in its Python oracle.
  Preserve one read snapshot, all 112 tables, ambiguous inventory, branch
  provenance and existing script-reuse hypotheses. Refuse books requiring
  historical observations, occurrence/binding services or dataset matching.
  The full historical constructor and registered transports below supersede
  these source refusals for product reports; the bounded constructor is retained
  only as a prerequisite checkpoint.
  See the [inventory checkpoint](docs/reference/rust-shell.md#psbt-native-inventory-admission-checkpoint-r5-privacy-psbt-partial).
- [x] Capture PSBT historical/adversary baselines through Mirror's native index
  and SQL source interfaces. Preserve public-only components, reviewed anchor
  exposure and bounded uncertainty inside one scope snapshot; compare unchanged
  Python bytes and all 112 tables; see the
  [historical checkpoint](docs/reference/rust-shell.md#native-psbt-historical-baseline-r5-privacy-psbt).
- [x] Verify the native PSBT CLI/file and daemon adapters against unchanged
  Python bytes, both offline-switch states and all 112 tables; see the
  [adapter checkpoint](docs/reference/rust-shell.md#psbt-clifile-and-daemon-adapter-acceptance-r5-privacy-psbt).
- [x] Register the reduced PSBT privacy CLI/file and daemon reads with exact
  whole-process bytes, all 112 tables, strict no-egress and zero hybrid fallbacks.
  Preserve native unhandled-debug semantics and kill all 21 transport/registration
  mutations. Product served-by counts are non-zero; see the
  [registration checkpoint](docs/reference/rust-shell.md#registered-psbt-privacy-reads-r5-privacy-psbt).
- [x] Port immutable captured analysis snapshots, physical occurrence resolution
  and the in-memory public observer projection as a Mirror prerequisite.
  The 195-case oracle preserves all 112 tables and records Python's ambiguous
  occurrence ordering across eight hash seeds. This does not ingest raw
  observations, synchronize the durable index or register Mirror; see the
  [index prerequisite](docs/reference/rust-shell.md#mirror-index-prerequisite-r5-partial).
- [x] Port Mirror's observation merge kernel and confirmation overlay as an
  unregistered prerequisite. The 339-case oracle includes eight fixed Python
  ambiguity-order variants and chained public projections, with byte and
  all-112-table checks. Durable publication remains open; see the
  [ingestion prerequisite](docs/reference/rust-shell.md#mirror-observation-merge-and-confirmation-prerequisite-r5-partial).
- [x] Port Mirror's full SQL source orchestration and coverage over the existing
  immutable index. Preserve wallet enrichment, reference activity, authored
  labels, indexed dataset matches, visibility budgets and custody freshness.
  The source oracle retains byte comparisons, all 112 tables, hash-seed
  variants and a separate Python whitespace-script reproduction; see the
  [SQL source checkpoint](docs/reference/rust-shell.md#mirror-sql-source-orchestration-r5-partial).
- [x] Port bounded in-memory Mirror traversal with captured Python vectors,
  byte-exact observer-aware traces/paths and named mutation killers; see the
  [traversal checkpoint](docs/reference/rust-shell.md#mirror-traversal-algorithms-r5-partial).
  This does not register Mirror or complete durable source orchestration.
- [x] Port in-memory Mirror clustering, observed reuse/co-spend findings and
  reversible opt-in hypotheses; see the
  [clustering checkpoint](docs/reference/rust-shell.md#mirror-clustering-algorithms-r5-partial).
- [x] Port captured-snapshot Mirror topology patterns with bounded fan-in/out,
  reconvergence and conditional peel candidates; see the
  [pattern checkpoint](docs/reference/rust-shell.md#mirror-topology-patterns-r5-partial).
- [x] Port Mirror attribution paths, exact dataset subject canonicalization and
  captured-row matching with independent visibility budgets; see the
  [attribution checkpoint](docs/reference/rust-shell.md#mirror-attribution-and-dataset-algorithms-r5-partial).
  SQL sourcing and dataset lifecycle/query services remain separate.
- [x] Port conditional Mirror entropy (exact value-class partitions, bounded
  intrafees, link counts and cooperative budgets) and full captured-index
  analytics composition; see the
  [entropy checkpoint](docs/reference/rust-shell.md#mirror-entropy-and-analytics-composition-r5-partial).
- [x] Preserve legacy non-finite JSON and lone surrogates through Mirror SQL
  sourcing, source commitments and observer aliases. Retain independent typed
  node identity checks and the Python malformed-manifest reproduction; see the
  [legacy JSON checkpoint](docs/reference/rust-shell.md#mirror-legacy-json-compatibility-r5-partial).
- [x] Port bounded observer-scoped Mirror SQL views and selected analytics, with
  byte/all-table parity, no-egress and mutation checks; see the
  [SQL view checkpoint](docs/reference/rust-shell.md#mirror-bounded-sql-views-r5-partial).
- [x] Port bounded RAM-only process/book-bound Mirror handles with byte, replay,
  restart, all-table and no-egress checks; see the
  [handle checkpoint](docs/reference/rust-shell.md#mirror-process-and-book-bound-handles-r5-partial).
- [x] Compose the native Mirror report over SQL views and existing analytics,
  preserving public observer knowledge, private relevance and bounded report
  projection; see the [report checkpoint](docs/reference/rust-shell.md#mirror-report-projection-r5-partial).
- [x] Prepare Mirror report scope/table adapters, CLI scope/format forwarding and
  daemon empty-argument validation, keeping product routes unregistered until
  durable recovery acceptance; see the
  [transport checkpoint](docs/reference/rust-shell.md#mirror-transport-adapters-awaiting-registration-r5).
- [x] Port Mirror's durable source triggers and replaceable contributions with
  canonical bytes, all-112-table commitments and no-consent native driver checks;
  see the [durable checkpoint](docs/reference/rust-shell.md#mirror-durable-triggers-and-contributions-r5-partial).
- [x] Port Mirror's incremental synchronization and generation publication,
  retaining affected-region context, tip-only generations and attribution expiry;
  see the [synchronization checkpoint](docs/reference/rust-shell.md#mirror-incremental-synchronization-r5-partial).
- [x] Integrate durable Mirror report reads with retained generations, exact
  all-table parity and caller rollback; see the
  [integration checkpoint](docs/reference/rust-shell.md#mirror-durable-read-integration-awaiting-recovery-and-registration-r5).
- [x] Verify Mirror's durable SQLite/SQLCipher recovery after process kills at
  every write and commit boundary, with Python byte/all-table parity in DELETE
  and WAL modes; see the
  [recovery checkpoint](docs/reference/rust-shell.md#mirror-durable-recovery-r5-partial).
- [ ] Finish Mirror's CLI/daemon acceptance with
  non-zero served-by counts. Preserve deterministic native
  ambiguity ordering.
- [x] Register native Chain Analysis overview/trace/path, synchronous entropy,
  case list/get/compare, label listing and dataset list/get/query reads through
  the CLI and daemon, retaining byte/all-table parity and zero fallback; see the
  [read checkpoint](docs/reference/rust-shell.md#chain-analysis-local-read-checkpoint-r5-partial).
- [x] Finish the Chain Analysis read port: PSBT analyze/compare/entropy, dataset
  preview, entropy/PSBT-entropy/dataset-preview `.start`, `jobs.get`/`jobs.cancel`
  and `internal.chain_analysis.stage`, with purpose/book-scoped source grants,
  lock/profile-switch/restore fencing and byte/all-table process parity; see the
  [completion checkpoint](docs/reference/rust-shell.md#chain-analysis-psbt-preview-and-receipt-completion-r5).
  AI projections stay Python.
- [ ] Share the native analysis receipt/grant runtime with the dataset
  import/discard `.start` workers when the operations slice registers them.
- [x] Port chain-analysis label upsert/import/delete, case save/delete and
  dataset revoke/discard through one native service, with CLI/daemon byte
  parity, all-112-table checks, SQLite/SQLCipher rollback and named mutations;
  see the [local mutation checkpoint](docs/reference/rust-shell.md#chain-analysis-local-mutations-r5-partial).
- [x] Port all eight chain-analysis `watches` commands and daemon kinds with
  CLI/daemon byte parity on encrypted books, all-112-table checks and named
  mutations; see the [watch checkpoint](docs/reference/rust-shell.md#chain-analysis-evidence-watches-r5-partial).
- [x] Port the five chain-analysis `sources` commands and daemon kinds (plan,
  authorize, list, revoke, queue) with byte parity, all-112-table checks and
  named mutations; see the [source-grant checkpoint](docs/reference/rust-shell.md#chain-analysis-source-grants-r5-partial).
- [x] Port the chain-analysis operations assignment: watches, sources,
  acquisition plan/apply, CLI and daemon dataset import with the import/discard
  job starters, and the daemon background worker (source runner, watch tick and
  event delivery); see the [plan checkpoint](docs/reference/rust-shell.md#chain-analysis-acquisition-plans-r5-partial),
  [import checkpoint](docs/reference/rust-shell.md#chain-analysis-dataset-import-r5-partial)
  and [source runner record](docs/reference/rust-port-egress.md#chain-analysis-source-runner-r5).
- [x] Integrate the chain-analysis operations and reads branches (R10): keep one copy
  of `analysis_index::runtime`, `reads/preview.rs` (plus `stream_claims`) and
  the daemon runtime hunks, sort the combined chain-analysis kinds into one
  block, and drop the `dataset_stream` shim.
- [x] Port full-report, Austrian bundle and transaction CSV artifacts, saved
  export registration and their daemon kinds. Preserve
  sealed summaries, hashes and phase-4 append-only impact history.
  Completion computes hashes, exact summaries and authoritative dependencies
  under retained admission. Complete normalized DB sequences and native
  CLI/daemon process oracles prove byte parity and zero CSV fallbacks, including
  desktop capital-gains CSV. Graphless Liquid dependency capture now matches
  Python's local parse-success boundary, with stored identity and ambiguity
  guards intact. Platform transaction formats are recorded below; see the
  [CSV transport checkpoint](docs/reference/rust-shell.md#csv-export-transport-checkpoint-r5-tenth-continuation).
- [x] Add the isolated deterministic `rust_xlsxwriter` renderer and strict
  openpyxl content oracle for all report workbook shapes; port transaction-list
  XLSX projection, publication and CLI/daemon registration with zero fallbacks.
- [x] Port Austrian E1kv XLSX projection and CLI/desktop registration through
  native completion; compare workbook content, actual hashes, explicit filing
  and every database table, with zero hybrid fallbacks.
- [x] Port full-report XLSX, including profile-wide verification, CLI/desktop
  registration, actual-byte saved hashes and repeated explicit filing; compare
  openpyxl content and every database table with zero hybrid fallbacks.
- [x] Port year-handoff XLSX projection, CLI/daemon registration, saved
  completion and explicit filing; compare openpyxl content, all 112 tables
  and native routing. See the [worker B checkpoint](docs/reference/rust-shell.md#year-handoff-xlsx-checkpoint-r5-reports-worker-b-partial).
- [x] Port CoinTracking/Blockpit CSV through `transactions export` and
  `ui.transactions.export_platform_csv`, preserving exact UTF-8 CSV bytes,
  current journals, scoped quarantines and the reference no-registration
  boundary. See the [platform checkpoint](docs/reference/rust-shell.md#platform-csv-checkpoint-r5).
- [ ] After migration parity, correct platform CSV reference bugs in a separate
  behavior change: unused aggregate overflow, empty-date all-time failure and
  empty exact journal values masking legacy amounts. The
  [platform checkpoint](docs/reference/rust-shell.md#platform-csv-checkpoint-r5)
  links the disposable repro; keep current parity until that change is accepted.
- [x] Port explicit saved/filed markers and filing a captured local export,
  preserving sealed identity, frozen dependency copies and existing impact history.
- [x] Port the hand-written text PDF writer and register `reports export-pdf`,
  `reports export-exit-tax-pdf` and their desktop kinds natively (byte parity).
- [x] Register the summary report (`reports export-summary-pdf`,
  `ui.reports.export_summary_pdf`) natively in the approved
  [shared report design](docs/reference/report-design.md) and move the full
  report, Austrian E 1kv, exit-tax and source-of-funds PDFs onto it (the
  fixed-pitch writer is gone).
- [x] Start desktop report exports with minimal disclosure. Offer a
  [compact source-of-funds PDF](docs/reference/source-of-funds-review.md#pdf-layouts)
  with an optional target ID and keep the project link in the final footer.
  Distinguish documented transfers from owner-attributed origins and show
  linked purchases separately in the preview and statement.
- [x] Roll out the [report design](docs/reference/report-design.md#rollout)
  one report per commit: XLSX, CSV, the source-of-funds bundle and native
  registration of every report export. The audit package renders no report
  and is ported separately ([done](docs/reference/rust-audit-mirror.md)).

## Rust backend R4

The [R4 journal pipeline design](docs/reference/r4-journal-pipeline.md) holds
the measured phase profile, the typed architecture, the performance budget
and the owner decisions it needs.

The separate [tax-engine speed pass](docs/reference/tax-engine.md#ledger-performance-checkpoint-r4-2026-10-30)
records the byte-parity checkpoint, phase timings and mutation equivalences.

- [ ] Get the owner's remaining decisions on book-open cost and the allocator;
  decisions 1–4 are recorded in the design.
- [ ] Retire the text-fusion journal build (`pipeline::Prepared`, `compute`,
  `compute_snapshot`, `Fusion`, `custody_with_fusion`). Since review
  [builds through `process::render_loaded`](docs/reference/r4-journal-pipeline.md#review-builds-through-the-same-path),
  only the frozen review-builds and fusion-parity comparisons and the
  examples use it. Done when those goldens compare through the typed path
  alone. `ledger_request::request_json` stays for the engine's text refusal.
- [x] R4-0: integrate custody, projection fixes, performance, fusion and the
  service/reference fixes on the R5 stack, with a linear replay and completed
  custody, parity and mutation gates; round 4 adds the R5/R4 continuations.
- [x] R4-1: commit the Rust end-to-end bench, bench-book generators and the
  regression record; record the baseline. The harness, generators and record
  format and four recovered baseline records are integrated.
- [x] Establish compact retained-calculation storage in Python with the Rust
  schema mirror, report/AI parity, coexistence and backup/restore evidence; see
  [the storage measurements](docs/reference/r4-journal-pipeline.md#compact-storage-implementation-measurements).
- [x] Establish deterministic journal ids and changed-row writes in Python as
  the R4-12 persistence reference.
- [x] Scope the 128 MiB journal rebuild cache in Python as the R4-12 reference.
- [ ] R4-2 to R4-8: typed rows, custody stages and fusion, one step per run,
  each with the full mutation catalog rerun and before/after timings.
  R4-2's first prototype stopped at 0.301 s against its 0.250 s target;
  the continuation adds typed rows, book-local identifiers and typed network
  observation admission, with an explicit timed boundary to unported stages.
  This is a partial R4-2 checkpoint; R4-3 and the remaining acceptance gates
  remain open. See the [checkpoint](docs/reference/r4-journal-pipeline.md#typed-row-and-admission-checkpoint-r4-2-partial).
  Complete typed components/evidence and measure the remaining conversion cost
  before accepting R4-2/R4-3
  ([earlier probe](docs/reference/r4-journal-pipeline.md#recovered-baseline-and-r4-2-target-probe)).
  R4-4's first typed compilation/output probe stopped at 0.389 s against
  its 0.153 s generic target
  ([probe](docs/reference/r4-journal-pipeline.md#r4-4-typed-compilation-probe-stopped)).
  The subsequent R4-4/R4-5 kernel pass retains existing stage representations
  and meets both CPU targets: interpretation 3.05–4.12× and gaps 2.02–2.16×
  faster across generic/multi-wallet 2k/20k. See the
  [kernel checkpoint](docs/reference/custody-engine.md#interpretation-and-gap-kernel-checkpoint-r4)
  for parity and touched-file mutation scope. Overall custody and the
  R4-2–R4-8 integration budget remain open.
  R4-6's partial quantity probe also stopped for re-planning: compute missed
  both targets and boundary conversion grew; no implementation was accepted
  ([measurements](docs/reference/r4-journal-pipeline.md#r4-6-partial-quantity-target-probe)).
  Its quantity kernel follow-up
  retains the existing stage boundary and reaches quarter-time process CPU
  including output construction (4.3–4.8× faster); the earlier wall budget
  and the complete typed pipeline remain open.
  R4-7's finalized-output prototype also stopped: compute was 0.525 s generic
  and 1.135 s multi-wallet against 0.263/0.290 s limits; the typed rewrite is
  withdrawn pending [re-planning](docs/reference/r4-journal-pipeline.md#r4-7-finalized-projection-target-probe).
  A [projection/fusion kernel checkpoint](docs/reference/r4-journal-pipeline.md#projection-and-fusion-kernel-checkpoint)
  keeps stage models unchanged and reduces CPU, but the projection/request
  budgets and the no-engine-slowdown gate remain open.
  The native conversion checkpoint
  adds `ledger_typed`, passes its response directly to rendering and borrows
  renderer operands. Replace fusion's request value/decoder and the quantity
  and finalized `stage_value` adapters before claiming the typed R4-8 handoff.
- [x] R4-9 native loader: **fully accepted, with no pending exceptions**.
  Python/native mixed revision references now share one typed validation error.
  The fresh 22,528-case composed and 16,384-case non-BLOB audits match exactly;
  all forty former message exceptions are stable across eight hash seeds.
  All 357 loader recipes are killed; the inherited 2,292-entry custody campaign
  remains complete. Fresh 24,000 books/1,030 permutations, 159 retained replays
  and permutations, focused census/shadow and static gates pass. Python retains
  production authority.
  Source exhaustive audits and mutation acceptance are inherited from
  t3code/r4-9-loader-determinism@aaf6216e3. Fresh R9 verification passes all
  274 loader/BLOB cases, the 24,000-book/1,030-permutation custody campaign,
  159 archived requests and permutations, and focused census/shadow. The
  remaining combined parity and mutation gates are the R10 item below.
- [ ] Close the combined R10 gaps: the full mutation kills on the integrated
  stack, run with `crates/mutation-check`.
- [ ] R4-10 to R4-12: pre-build repairs, rendering and joins, persistence,
  each with byte or database-dump parity.
- [ ] Finish the [R4-10 auto-pricing checkpoint](docs/reference/r4-journal-pipeline.md#r4-10-auto-pricing-checkpoint):
  finish mutation and CPU acceptance.
  Cached pricing, source-overlap repair/warnings, and drifted legacy-pair refresh
  with profile reload have unregistered native interfaces and complete-dump
  oracles. The combined stage and split repair/price interface for R4-13 retain
  whole-pipeline rollback after later build/persistence failures.
  The [scenario replay checkpoint](docs/reference/r4-journal-pipeline.md#r4-10-scenario-replay-checkpoint)
  freezes 505 stored scenarios from the twelve generators and passes 1,010
  plaintext/SQLCipher file comparisons; ten schema refusals are tracked
  separately. The [generated and recorded campaign](docs/reference/r4-journal-pipeline.md#r4-10-generated-and-recorded-campaign)
  now completes 24,000 seeds and 1,030 permutations: 24,815 stored operands,
  49,630 file comparisons and 215 separate schema refusals. Historical replay
  and 89 fresh full-book captures also pass both file drivers. Fresh source
  activity is measured separately. The [mutation/census checkpoint](docs/reference/r4-journal-pipeline.md#r4-10-mutation-and-census-checkpoint)
  closes the 81 pre-build recipe kill set and records fresh handler activation
  and domain-skip outcomes. Core shadow passes; census and report coverage
  completes across initial runs and exact continuations after recorder fixes.
  Three recorder/guard mutations and all 112 inherited journal mutations are
  killed. All 280 transfer/daemon recipes also pass. Custody mutation execution,
  the branch audit and whole-stage cache/CPU acceptance remain open.
  The [numeric branch follow-up](docs/reference/r4-journal-pipeline.md#r4-10-uncovered-numeric-paths)
  adds binary-number refusal and exact infinite-REAL dump witnesses, with 530
  file comparisons and 19 killed numeric/dump mutations. Remaining branch
  dispositions, inherited custody gates and final campaign binding still block
  acceptance. A further 32 input witnesses pass 658 file comparisons and 12
  additional mutations. The [branch/cache checkpoint](docs/reference/r4-journal-pipeline.md#r4-10-branch-and-cache-checkpoint)
  dispositions all 104 remaining executable-region entries and kills 116
  pre-build, 112 journal and three recorder recipes in an isolated final-source
  run. Whole-stage default-cache 20k medians meet 0.03 s; scoped-cache
  multi-wallet is 0.034666 s, with its complete cost breakdown recorded.
  All 2,327 inherited custody recipes also pass across verified prefixes and
  a targeted continuation. Final campaign binding and acceptance remain open.

- [ ] R4-9 to R4-12: native loader, pre-build repairs, rendering and joins,
  persistence, each with byte or database-dump parity.
- [x] Finish the [R4-10 pre-build boundary](docs/reference/r4-journal-pipeline.md#r4-10-functional-acceptance):
  ordered source repair/warnings, legacy refresh/profile reload and cached pricing,
  including later-failure rollback and result-field parity. The final binary passes
  56,300 complete SQLite/SQLCipher comparisons across the full generated campaign,
  historical recordings, upgraded fixtures, frozen/edge cases and census/shadow
  books. All 2,838 catalogue entries are killed; combined-run qualifications and
  complete activity accounting are in the acceptance record. Python's known
  `L-BTC` and fractional-msat bugs remain unchanged, with repros.
- [ ] Resolve the scoped-cache multi-wallet pre-build CPU budget during R4-13
  whole-pipeline measurement. Its 20k median is 0.034666 s against 0.03 s;
  default-cache books meet the target. The acceptance record preserves all
  samples and the complete cost breakdown; the shared 128 MiB cache is unchanged.
- [ ] Reject fractional legacy msat before the source-overlap fingerprint
  conversion can collapse distinct amounts. The native journal pipeline kept
  Python's behavior, so the fix changes stored data and needs owner sign-off
  and updated goldens.
- [ ] Fix the lineage-exists refusal on repeated evidence-only legacy pair
  drift when sorted parent selection supersedes the current revision. The
  native full-dump vectors kept Python's refusal; update them with the fix.
- [ ] Finish the R4-12 persistence checkpoint:
  close the CPU write-floor budget, exhaustive persistence mutations and inherited
  campaign gates before wiring production in R4-13. The unregistered service,
  complete dump oracle and caller-owned storage scopes are implemented.
  Borrowed bindings, shared source encodings and cached posting metadata avoid
  repeated work; final 20k CPU passes one of eight required fresh/unchanged
  cells. Unchanged builds still need a cheap comparison path. Corrected appended
  benchmark inputs carry distinct raw identities and assert actual writes.

  repeated work; the last complete five-pair campaign passes one of eight
  required 20k fresh/unchanged cells. A later schema-preserving digest probe
  missed the generic unchanged CPU budget over five pairs and was withdrawn;
  its retained-row regression witnesses and measurements are recorded in the
  checkpoint. A borrowed retained-row probe records all four 20k read floors.
  Fresh-connection SQLCipher reads exceed the old allowance; read floor + 0.15
  seconds is proposed for unchanged cells. Fresh keeps the write floor. A
  quiet-host repeat and cheap unchanged comparison remain open. A later typed
  comparison prototype also missed the proposed unchanged allowance over five
  pairs and was withdrawn; its measurements and an integrated negative-zero
  rewrite witness remain, with a targeted `JP-signed-zero` kill. Corrected
  appended benchmark inputs carry distinct raw identities and assert actual writes.

  close the accepted CPU budgets (read floor + 0.15 s unchanged; write floor +
  0.15 s fresh), exhaustive persistence mutations and inherited campaign gates
  before wiring production in R4-13. The unregistered service, complete dump
  oracle and caller-owned storage scopes are implemented. Independent borrowed
  read floors were repeated over five connections per driver and shape, with
  exact dumps and load averages. The closest direct comparison is now retained
  under the owner's incremental optimization rule. Generic SQLite 20k baseline
  and candidate minima improve, but their load ranges differ and both accepted
  budgets remain open. The alternating native-baseline harness records a slower
  single fresh 2k sample explicitly. Exact coefficient comparisons now avoid
  unchanged decimal formatting at every width; five alternating pairs improve
  each tested width from 40 to 4,096 digits; scale-based layout checks improve
  full decimal equality from 12 to 4,096 digits. Singleton timestamp tracking also
  improves an exact changed-book comparison across six runtime orders. Native
  timing operations now use fresh processes so the SQL floor cannot bias
  allocator state. Bounded exponent validation also avoids coefficient digit
  counts; its focused pairs improve at every measured width, while complete
  store timings remain contention-qualified. Empty retained tables now skip
  comparison sorting and timestamp-group construction; fresh paired CPU improves,
  while the unchanged paired cell regresses slightly and acceptance stays open.
  The correctness continuation
  pins both physical drivers' caller contracts, kills all 410 journal recipes,
  and completes generated, retained and fresh custody/render replay shards.
  Finish the full CPU gate alongside the exhaustive per-decision branch map,
  full census/shadow and complete custody mutation campaign; acceptance remains
  open beyond CPU.
  Historical signed-zero, retained-column and mixed-clock witnesses remain.
  Corrected appended inputs carry distinct raw identities and assert actual writes.
  R4-9's test-only loader now constructs the current custody records directly;
  generic 20k still takes 0.505 s CPU / 0.509 s wall against 0.30 s. It remains
  unaccepted pending the typed consumer boundary, full legacy fidelity and
  complete parity/mutation gates.
- [ ] Finish the R4-11 rendering checkpoint:
  close scalar/refusal gaps and complete the final integrated mutation
  and inherited campaign gates. The performance follow-up
  meets the historical wall-clock targets. The boundary continuation
  repairs integer refusals, holding keys and nonfinite detail/summary values;
  the later scalar continuations below close the actual-surrogate repros.
  The complete acceptance gates remain open.
  The allocation continuation
  preserves all 379 prior records and expands the corpus to 383 cases. Eleven
  focused mutations are killed; the full campaigns remain open. Five alternating
  pinned pairs give 0.151179 s generic and 0.179153 s multi-wallet CPU at 20k;
  both still miss 0.15 s, and checkpoint comparisons do not isolate the regression.
  The borrowed-pricing continuation
  passes the isolated CPU budget with exact state bytes: 0.125116 s generic and
  0.145054 s multi-wallet in five alternating pinned pairs. Final fidelity and
  integration changes still need a fresh CPU check.
  The legacy-float continuation
  preserves those 383 cases and adds 39 audit/carry witnesses. Native audit
  floats and nonfinite transfer quantities preserve overflow through rendering;
  persistence refuses nonfinite msat and restores every table. Eleven focused
  mutations are killed. Fresh CPU pairs do not recertify both 20k budgets;
  surrogate/decimal refusal fidelity, typed integration and full gates remain open.
  The controlled CPU comparison
  reestablishes both budgets on unchanged native source in seven alternating
  pairs: 0.121545 s generic and 0.146205 s multi-wallet CPU, with exact state bytes.
  The ordered-refusal continuation
  repairs the malformed-decimal repro with a cold traversal and pins 550 refusal
  cases with exact UUID consumption. Seven focused mutations are killed;
  surrogate scalars, successful lazy decoding and the complete gates remain open.
  The native ledger continuation
  matches 990 Python ledger states/refusals with exact identity consumption.
  The partial native builder assembly
  matches 1,254 complete states/refusals with exact UUID consumption. Native
  ownership graph consumption, the probe handoff and final acceptance remain open.
  Python retains production authority.
- [x] R4-14: expose the native automatic-pairing journal stage by reusing
  transfer suggestions, rules and bulk exact pairing. Pin repeated-pass and
  caller-transaction database parity on SQLite and SQLCipher, hash-seed sweeps,
  generator/recorded books and named mutations. The [CPU acceptance](docs/reference/rust-pairing.md#cpu-acceptance-2026-10-31)
  reaches 13.02× / 11.75× Python at 20k. CLI pairing is integrated under R4-13;
  desktop, AI and freshness journal routes retain Python.
- [ ] R4-13, R4-15 and R4-16: CLI and daemon journal commands, integration of
  automatic pairing, the freshness journal job and the authority switch.

  reaches 13.02× / 11.75× Python at 20k. Pairing journal routes remain Python.

  reaches 13.02× / 11.75× Python at 20k. CLI, desktop and freshness pairing are
  integrated; the assistant's no-pairing step is native, awaiting the R6 chat loop.
- [ ] R4-13 and R4-16: CLI and daemon journal commands, integration of
  automatic pairing and the authority switch.
  R4-13's composition checkpoint
  wires native load through persistence, ordered progress and outer rollback.
  The continuation imports cached pricing, R4-14 pairing and renderer boundary
  hardening; it adds real-pricing and abrupt-death recovery probes. Production
  resolution and both repair stages are still missing from the committed handoff.
  Integrate real R4-10 pre-build, close full-pipeline parity/mutation and speed
  gates, then register CLI and daemon in separate verified commits. Reconcile
  the desktop daemon's pairing default with R4-14 before changing its route;

  The continuation imports complete R4-10 pre-build, R4-14 pairing, renderer
  boundary hardening and persistence recovery. Its real pre-build adapter retains
  profile reload and distinct repair/build/store/filed-report clocks; complete
  process vectors include active repairs and late rollback. Production
  scope resolution is now bound and plain CLI processing is registered with a
  byte-identical rollback guard for refusal replay through the hybrid launcher.
  The CLI automatic-pairing flag now shares the scoped native refresh service,
  retaining Python's first stale-rebuild commit and rolling back pending pairs
  with a failed second rebuild. Desktop processing shares the freshness slot
  and native journal service, with scoped argument authority, ordered progress,
  cancellation and connection-owner retirement. The assistant's no-pairing
  step uses the same native service and awaits the R6 chat loop. Typed refusals
  are answered natively. The desktop journal reads, quarantine page and
  quarantine resolution are native and registered. Finish the auto-pair, desktop and assistant campaigns
  and inherited mutations.
  The third continuation integrates the requested loader/BLOB, pre-build,
  render and persistence tips, adds resumable complete-process shards, and
  repairs network-refusal metadata and merged BLOB conversion defects. Its
  seventeen frozen process books preserve every inherited record. Fresh full
  campaigns pass 25,030 generated comparisons and 318 retained-recording
  comparisons, including ordered result bytes and exact refusals. The full
  inherited mutation gates remain open.
  The test-only refresh coordinator now owns atomic pairing/rebuild commits,
  ordered result bytes, skipped-pairing refusals and WAL/cache restoration.
  Its 57 complete reference books cover both commits, skip-current and failure
  recovery. Bind it to production while preserving desktop pairing and scoped
  AI no-pairing behavior. Track speed acceptance separately;
  unregistered probe results do not authorize production routing. The fresh
  four-book CPU record includes real native pre-build and 20 exact paired
  dumps. The prepared-book pipeline now meets the 4× target on all four bench
  books (4.68–6.94×); recheck
  it on the registered route.
  The fourth continuation integrates the later renderer audit/native scalar
  ledger and retained-row persistence tips, repairing their borrowed model
  compatibility. Full lossless builder/joins/persistence handoff remains open;
  its stage integration checkpoint does not register any journal route or
  recertify the earlier complete-process campaigns.
- [x] R4-15: bind the freshness journal handler and post-wallet local refresh
  through the shared native service, holding the foreground execution slot
  throughout. Default desktop sync/freshness routing matches Python on both
  loopback protocols, including pairing authority, cancellation and lifecycle
  retirement. Python cancellation rounds 7/7b and interruptible native backoff
  share the same fences.
  Production Rust returns its refusal.
  Lossless refusal closure, inherited campaigns and timing acceptance remain
  on the R4-13/R4-16 tracks.

  ownership graph consumption is completed by the
  native ownership continuation,
  which compares 1,435 complete outcomes. The
  lossless probe handoff
  closes all four actual-surrogate repros and matches all 1,435 cases through
  fresh and cached executable reads. The
  nonfinite response continuation
  adds 1,776 builder/ledger outcomes and repairs diagnostic float sums, wallet
  mapping lookup and JSON NaN holding-key identity. Complete custody/Austrian
  nonfinite coverage, successful lazy decoding, shape/refusal/UUID campaigns
  and final acceptance remain open.
- [ ] R4-13 to R4-16: CLI and daemon commands, automatic pairing, the
  freshness journal job and the authority switch.

## Rust backend R6 AI chat

The [R6-7 checkpoint](docs/reference/rust-shell.md#ai-chat-r6-7) serves
`ai.chat`, its controls, chat history, `kassiber chat` and the `chats` leaves
natively; since [native chat](docs/reference/rust-native-chat.md) product
builds serve them and chat turns write through the native executor.

- [x] R6-7: the chat turn, cancel and consent, history kinds, `chat` and
  `chats`, with the stream driver `tests/test_rust_ai_chat.py`.
- [x] Turn the chat gate on for product builds: the `native-chat` feature is
  gone ([native chat](docs/reference/rust-native-chat.md)).
  `tests/test_cli_chat.py` passes through the hybrid candidate with every
  call, the daemon's included, served by Rust, and the AI tests of
  `tests/test_daemon_smoke.py` pass with a Rust daemon, all 87.
- [x] `test_ai_chat_mutating_tool_consent_preview_redacts_secrets` reads the
  consent reply and the denied result in either order, as the desktop does.
- [x] Give `kassiber chat` a cooperative Ctrl-C (cancel the turn, keep the
  REPL); see the
  [R6-8 checkpoint](docs/reference/rust-shell.md#mcp-server-and-cooperative-chat-ctrl-c-r6-8).
- [ ] Give `kassiber chat` line editing without a new dependency, or record
  the owner's decision to keep the difference.
- [x] Python's `kassiber chat` lost its daemon child on a terminal Ctrl-C
  (`tests/rust_port/repro_chat_ctrl_c_kills_daemon.py`); round r7-6 starts it
  in its own process group, as Rust does, and `tests/test_rust_chat_interrupt.py`
  runs the same terminal scenarios on both.
- [ ] Save a tool turn's whole visible answer, not its last leg's text, as the
  chat history message.
- [ ] Count the whole egress ledger in the privacy receipt once the daemon has
  a process-wide product ledger (`ui.egress.snapshot`).

## Rust Python fix round r7-6

The r7-6 port follows the round's nine
Python fixes on `t3code/rust-pyfix-6`.

- [x] Port the six differing behaviours (restore staging under a linked temp
  root, chat cursor resume, wire-name journal refresh, `invalid_wallet_config`,
  JSON-format import refusals, dashboard alias buckets) and the maintenance
  `sync` refusal, which also differed.
- [ ] When S8 to S10 (c62d918c4) merge, resolve the dashboard hunks this way: size buckets by the canonical period inside `bucket_size` (with the
  `4years` aliases) and measure "all" to `until` when given.
- [ ] Replace the remaining hard-coded 112-table assertions in the Rust parity
  tests with the store manifest's table list; the merged schema has 113.
- [ ] Port main #679's AI tool-error remediation and allowlisted details;
  r7-6's port adds only the hint to the mutating executor.

## Rust backend R6 AI tools

The [R6-5b checkpoint](docs/reference/rust-shell.md#ai-tool-writes-previews-and-projections-r6-5b)
serves 99 of the 100 read tools and the mutating executor natively, with the
custody AI audit writer and the consent previews. These still refuse with
`not_implemented`:

- [x] Port the Lightning node snapshot's `_for_ai` projection and unrefuse
  `ui.connections.node.snapshot`; the quarantine groups, row verification
  and dismissal tools are native too
  ([native chat](docs/reference/rust-native-chat.md)).
- [x] Unrefuse the AI export targets: the `pdf` and audit-`package` targets
  of `ui.reports.export` and `ui.source_funds.export` run natively
  (`test_pdf_and_audit_package_export_targets_run_natively`).
- [x] Port commercial evidence review (`ui.btcpay.provenance.review`).
- [x] Port the direct-sync wallet path, so AI and desktop `ui.wallets.sync`
  also cover selections with no source or only paused ones
  ([wallet-sync gaps](docs/reference/rust-native-wallet-gaps.md), Q5/Q6).
- [x] Port the direct-sync path for file-sourced wallets: a selection of them
  still hands `wallets sync` through freshness to Python
  ([sources gaps](docs/reference/rust-native-wallet-gaps.md#native-sources-round-2) S5).
- [x] R6-7 chat: duplicate call ids and the chat loop's consent records, then
  register chat once the refusals above are gone (design §7 item 1).

## Rust backend R5 transfers and review

The [partial checkpoint](docs/reference/rust-shell.md#transfers-and-review-classification-r5)
serves all five stored reads, fourteen authoring commands (rule CRUD/toggles,
dismissals, pair/unpair/update, payout create/delete, component and gap plan/apply),
suggestions/bulk pairing/rule application, component list/show, and gap list/review.
The [review routes checkpoint](docs/reference/rust-shell.md#review-workflow-routes-r5-review-1)
adds review cases/plan/apply and their desktop kinds plus `ui.review.request_input`:
**29/29 CLI leaves and 28/28 desktop kinds**, with full normalized row parity.
AI projections remain Python.

- [x] Port pair/unpair/update using the shared custody stage, including native
  residual/conflict validation, append-only revisions, immutable rows, Python
  commitments and atomic journal invalidation. Pin 115 operations against Python.
- [x] Port payout deletion with complete-row parity, atomic rollback, desktop
  attribution and a named mutation catalog.
- [x] Port payout creation with fixed-source complete-row/refusal parity, atomic
  invalidation, native desktop dispatch and named mutation acceptance.
- [x] Port component plan/apply (create, revise, undo, activate, supersede) with
  version-bound apply, conservation/route barriers, complete normalized row
  parity after mixed authoring/revision sequences and named mutations.
- [x] Port gap plan/apply and desktop kinds with version-bound candidate
  fingerprints, append-only corrections and filed-report impacts. Reuse the
  pure R2 gap search; pin complete rows, late-failure rollback and mutations.
- [x] Register suggestions, bulk pairing and rule application through the shared
  R4 pairing library, with command-level full-row parity, atomic dry runs,
  daemon coercion/authorship, hybrid process witnesses and named mutations.
- [x] Port component list/show with the shared materializer, private CLI opt-in,
  safe desktop projection, exact filters/pagination and read-only DB parity.
- [x] Port gaps list/review with their desktop kinds, version-bound cursor pages,
  canonical freshness/blockers, historical reviews and unchanged database parity.
- [x] Port review cases/plan/apply and `ui.review.request_input` through the
  shared journal service, registering all six routes plus the input request with
  byte/all-table parity against Python's daemon and CLI, zero fallbacks and named
  mutation kills; see the
  [review routes checkpoint](docs/reference/rust-shell.md#review-workflow-routes-r5-review-1).
  The library history (transfers-10 to transfers-17) is in the
  [raw-composition checkpoint](docs/reference/rust-shell.md#raw-review-composition-and-authoring-refusals-r5-transfers-17-partial).
- [ ] Bring the review build to the R4 speed targets. On `book-2000`, native
  `review cases` and `review plan` take 1.8× and 1.6× less process CPU than
  Python, short of ≥4× end to end until the custody performance work lands.

Retain readiness barriers rather than reading stale journals; see the
[review adapter handoff](docs/reference/rust-shell.md#review-integration-handoff).
The [R4-14 pairing library](docs/reference/rust-pairing.md) now supplies the
matcher/rules/bulk implementation and its oracle/mutation evidence. R4-15 now
binds its atomic journal boundary for freshness; standalone desktop/scoped-AI
journal registration remains on R4-13.

## Rust backend R6

The [R6 port design](docs/reference/r6-ai-operator-port.md) lists the
census, slices, oracles and owner decisions. R6-1's libraries, R6-2's
broker (`kassiber --operator-broker-server` and its children), R6-3's
operator leaves, brokered routing and `ui.agent_access.*` kinds and R6-8's
`mcp` leaves are native, in product builds too.

- [x] R6-1: local IPC and child-process primitives (`crates/ipc`), the operator
  protocol and client, and the remaining ownership pieces; see the
  [R6-1 checkpoint](docs/reference/rust-shell.md#operator-protocol-local-ipc-and-ownership-r6-1).
  Its Windows code has not been compiled: build and run it on a Windows runner.
- [x] R6-2: broker service, server, runner and broker-child mode; see the
  [R6-2 checkpoint](docs/reference/rust-shell.md#operator-broker-service-server-and-children-r6-2).
  Its Windows arms have not been compiled: build and run them on a Windows
  runner.
- [x] R6-3: operator leaves, brokered routing, agent sessions and
  `ui.agent_access.*`; see the
  [R6-3 checkpoint](docs/reference/rust-shell.md#operator-cli-brokered-routing-and-agent-access-r6-3).
  Its Windows console Ctrl-C handler has not been compiled: build and run it
  on a Windows runner. The `/bin/ps` labels match Python on a Mac.
- [ ] R6-4: Touch ID flow (`operator touch-id ...` and
  `operator unlock --auth touch-id`). The port is native and its signed
  identity checks passed on a Mac; see the
  [R6-4 checkpoint](docs/reference/rust-shell.md#operator-touch-id-r6-4).
  Left: the hardware enroll/unlock/forget run with the Developer ID
  provisioning profile, which shows the actual Touch ID prompt.
- [ ] R6-5: AI tool catalog, executor, consent and projections; wire each tool
  as its R5 service lands (81 tools wait on R5, chain analysis the largest).
- [ ] R6-6: provider configuration, streaming HTTP, the provider broker client
  and discovery.
- [ ] R6-7: `ai.chat`, cancellation, consent, history, `chat` and `chats`.
- [x] R6-8: MCP server with direct and brokered books, and the MCP scenario
  of `test_operator_integration.py` under `KASSIBER_TEST_OPERATOR_BROKER=rust`;
  see the
  [R6-8 checkpoint](docs/reference/rust-shell.md#mcp-server-and-cooperative-chat-ctrl-c-r6-8).
  Its Windows stdio claim and chat console arm have not been compiled.
- [x] Turn the MCP gate (`native-mcp`) on for product builds: the feature is
  gone and no MCP tool is refused
  ([native chat](docs/reference/rust-native-chat.md)).
- [ ] Owner decisions in the design's risks section: registration timing,
  broker ledger rows, the broker bundle location, and an owner for chain
  analysis. Settled on 2026-11-02: Python and Rust brokers share one
  endpoint, and `unsafe` stays in `crates/ipc`.

## Accounting correctness and custody

- [ ] Correct the currency or evidence of a manual price without sending its
  displayed rate and total again.
- [x] Add [local Verus checks](docs/reference/testing.md#local-verus-proofs)
  for Austrian fee rounding and cutoff, elapsed days, month lengths,
  withdrawal fee caps and shared payment ranges. Extend coverage to lot
  consumption, FIFO, wallet basis, Austrian pools, custody eligibility and
  report admission. Keep release CI unchanged.
- [x] Compare [generated accounting histories](docs/reference/testing.md#generated-accounting-histories)
  against a local unit-by-unit reference with exact rational pool costs,
  including the US allocation change and separate Austrian Neu pools.
- [x] Require proofs and short comparisons on `ci-full` pull requests.
  Run [weekly accounting verification](docs/reference/testing.md#accounting-verification-in-ci)
  with rotating seeds, longer histories, mutation checks and replay commands.
- [x] Include the sending wallet's own network fee alongside the classified
  residual of a missing-wallet bridge. The gap story checks both the exact
  debit and the empty sending wallet.
- [x] Trace a verified exchange withdrawal back to an unambiguous pool of
  journaled, import-backed BTC purchases. The report names each exchange
  record separately and leaves uncertain origins open for review.

- [ ] Exchange fiat lost in the finalized tax projection: a custody slice
  keeps the row's `fiat_rate` and clears `fiat_value`/`fiat_value_exact`
  (`crates/custody/src/finalized_projection/principal.rs`), and the tax
  engine values a row by its rate before its stored value
  (`tax-engine/core/src/ledger/normalize.rs`, `spot_price`). A priced
  exchange row whose stored fiat is not the rate times the quantity (a
  fiat fee on top or taken off) is taxed at the rate: a Strike sale of
  0.001 BTC at `BTC Price` 100000 that credited 99 after a fee of 1 is
  booked with proceeds 100, and a buy that cost 1001 with basis 1000
  (PR #935 review R1-BUG-1).
  - Affected: importers that store a stated price beside a fee-adjusted
    total, namely Strike, Coinfinity, Pocket, the Kraken API trades and the
    Binance API fiat payments. Importers that derive the rate from the total
    (River, Bitstamp, Bitvavo, Bitfinex, the Binance CSV, CoinTracking,
    Blockpit, the generic ledger) are unaffected. A fee hidden in the spread
    is part of the exchange's price, which pricing never replaces
    (`journals/src/prebuild/pricing.rs`), and is not separable; leave it.
  - No fiat-fee column exists: importers fold an explicit fiat fee into
    `fiat_value`. The engine's buy entry already takes
    `fiat_in_with_fee = fiat_in_no_fee + fiat_fee`, but the walk passes 0;
    a sale's `fiat_fee` only means its BTC fee units.
  - Fix options: (a) the projection keeps the stored total, split across
    the row's custody slices by quantity with the rounding remainder on
    one slice so they sum to the stored total, so the fee is deducted in
    every country (no schema change); (b) store the fiat fee
    on its own, gross at the stated price, and let each country decide
    (migration, about 20 importers, sale expenses in the engine and
    reports). Choose after the Austrian rule below; both change tax
    amounts and need owner sign-off and the reviewed golden rewrite.
  - Owner or adviser question: are explicit purchase and sale fees
    deductible for Austrian Neuvermögen (§ 27a Abs. 4 Z 2, § 20 Abs. 2 EStG
    suggest not) and for Altvermögen speculation (§ 31)? If Neuvermögen
    excludes them, today's rate-only valuation is accidentally right there
    for the five importers above and (a) would be wrong; take (b) with a
    per-country switch. (b) then also covers the importers that derive the
    rate from a fee-adjusted total (Bitvavo, River and the rest above):
    their fee sits inside the rate and must be stored on its own as well,
    recovered from `raw_json` for existing rows.
  - Independent importer bug: Kraken API buys leave the fee out of the
    cost (`crates/wallets/src/file_import/exchange_api/kraken.rs`, `cost`).
  - Unknown: whether 21bitcoin and Coinbase sale amounts are already net
    of the fee.
- [x] Python reference (wrong numbers): FIFO lot order among acquisitions
  sharing `occurred_at` and `created_at` fell back to the random row id, so
  books built from the same import booked different gains. Composition, the
  tax projection and the latest transaction rate now follow the data's
  [same-time order](docs/reference/tax.md#same-time-order) (block height, file
  position, external id, content); file imports record each row's position,
  and `same-time-source-order-v1` sends processed books through one rebuild
  (`tests/test_lot_order_determinism.py`). Rust reads and writes the same
  order and books byte-identical journals
  ([same-time order](docs/reference/tax.md#same-time-order)).
- [ ] Order the remaining same-time readers by the source order: the bounded
  custody-gap worklist (`ORDER BY occurred_at, created_at,
  id` with `LIMIT`, only on books above the input-row bound), report and export
  row order among same-time journal entries (`occurred_at, created_at, id`,
  with ids derived from row ids), and the desktop's per-transaction running
  balance. None changes a booked amount; each can reorder same-time rows
  between books built from the same data.

- [ ] Resolve the remaining custody-core code-volume stop criterion in
  [plan 15](docs/plan/15-custody-simplification.md). Consumer/report cutover and
  performance verification are recorded there as complete. Do not remove
  migration, signed replay, immutable audit, or planner protections to meet
  the remaining criterion; it has not been waived by documentation cleanup.
- [ ] Represent separately timed fees for native multi-date HTLC routes.
  Preserve exact linkage while blocking automatic tax projection that would
  place a principal shortfall at the funding timestamp. Prove fee timing,
  in-transit custody, and cross-period balances/basis/reports. Looser matching
  or quarantine exclusion is not a fix.
- [ ] Resolve the remaining BTCPay folded-in-fee disposal cases. Sends that
  completed BTCPay payouts explain now book their fee separately, and a
  wallet-source send whose transaction another wallet names books as a move
  when the observed graph proves it (`btcpay_txid_exact`) and is held as
  `btcpay_send_unproven` otherwise (2026-12-05). Still held: a sweep to an
  exchange deposit (no observed graph proves the fee; a mixed batch with an
  owned receipt could prove it) and a send that also paid a third party. A payment to someone else BTCPay did
  not create as a payout (for example from its wallet send page) still
  carries the fee inside the amount and can overstate proceeds. Recover fee
  evidence from an authoritative source; correct net holdings alone do not
  prove correct tax treatment. The same unknown-fee hold could cover other
  graphless fee-inclusive sends (generic imports) naming an own wallet's
  transaction.
- [ ] Resolve the deferred unknown-change-script case: a self-transfer's change
  outside the ownership index can appear as an external disposal. Archived
  policies, historical derivation floors, and bounded deeper scans mitigate
  known scripts; genuinely unknown address-list change remains unresolved.
  Do not add a generic large-residual quarantine: it regresses legitimate
  partial payments. Preserve
  `test_mixed_spend_books_move_and_residual_without_phantom_fee`.
- [ ] Re-check Austrian moving-average wallet/address pool interpretation
  against primary guidance before enabling narrower pools or expanding support
  claims. Keep global-only behavior until the legal/product and chronological
  replay gates in [the pool plan](docs/plan/16-cost-basis-pools-and-employment-compensation.md)
  are satisfied; fee-bearing narrower-pool movement must fail closed.
- [x] Make the Austrian Alt/Neu disposal order configurable. See
  [book settings](docs/reference/tax.md#book-settings).
- [ ] Extend the Austrian basis marker to swap legs and self-transfer fees.
- [ ] Evaluate per-wallet physical-lot attribution only if a jurisdiction
  requires it. Current per-wallet basis allocation is not a physical-lot claim.
  The United States requires it from 2025 and Germany always: their books use
  the engine's wallet pool scope (`tax-engine/core/src/wallets.rs`, the lot
  methods, the plain moving average and DE's average; US books spanning
  2025 may use `global_then_wallet`); other countries keep the allocation.
- [x] Offer generic books the per-wallet pool for every supported method,
  retaining the global default ([pool scopes](docs/reference/tax.md#pool-scopes)).
- [x] Desktop [book settings](docs/reference/tax.md#book-settings) with
  preview and apply, pool choice at creation, rate age and policy history.
- [x] Compare and version [planning scenarios](docs/reference/tax-variants.md)
  over one projection. Expose policy choices and comparison totals through
  the read-only assistant and MCP tool.
- [x] [Plan a sale](docs/reference/tax-variants.md#planning-a-sale) across
  wallets with the Austrian indicative tax, including an Alt/Neu designation: a
  row on Reports, an answer in the search, and an assistant and MCP read.
- [ ] More quick answers in the search, as `sell 0.5` gives one: converting
  between BTC, sats and the book's currency, also at a past date, and what a
  wallet or the whole book is worth after tax. One result row each, local only.
- [ ] Planned sales, follow-ups: a tax
  figure for other countries (a rate the user states, then the registry's
  allowances and holding periods); expected fees; a faster first plan on books above 20,000 entries, where loading the
  book and finding each wallet's Altbestand take seconds.
- [ ] Planned sales: stop designating Neubestand at a loss once the year's base is
  used up. The tax is the same today, but it can take more sales than needed.
- [ ] Planned sales: rank every asset's Neubestand by its gain. A book that spells
  Liquid Bitcoin both `LBTC` and `L-BTC` can get a plan that is not the cheapest.
- [ ] Planned sales with loans: offer collateral that came back to another own
  wallet (left out today, so the plan understates what can be sold), and check
  that a loan beside a paired channel open in one wallet does not block.
- [ ] Per-wallet comparison for Austrian books with BTC/L-BTC swaps that carry
  their basis (refused today: "Cannot compare wallet pools across Austrian
  swap links").
- [ ] Check year menus, export presets and Overview labels against each
  book's tax year and `YYYY-YY` labels.
- [ ] Give the assistant and MCP `ui.profiles.update` as a mutating, non-reversible
  policy tool (always asks) whose plan step is its own `dry_run` preview,
  appended as Rust-only tools (`RUST_ONLY_TOOLS` in
  `crates/ai/tests/python_vectors.rs`, `RUST_ONLY` in
  `crates/mcp/tests/registry.rs`) with a skill-reference section. Adding a
  tool changes the tool lists hashed in the black-box goldens
  (`crates/kassiber/tests/black_box/golden/mcp/every_grant.txt`,
  `ai_chat/writes_ask_apply_and_undo.txt`,
  `ai_chat/broker_chat_tool_round_and_resumed_cursor.txt`), so it waits for a
  reviewed `KASSIBER_BLESS` run.
- [ ] Have Australian, New Zealand, Indian and South African tax
  professionals review their preview entries and open questions
  ([AU](docs/reference/tax-country-au.md), [NZ](docs/reference/tax-country-nz.md),
  [IN](docs/reference/tax-country-in.md), [ZA](docs/reference/tax-country-za.md)),
  write each country's vectors (`tax-country-<code>-vectors.json`), and add
  country layers (AU discount, IN VDA rules, ZA exclusion and inclusion
  rate) where the review asks for them.
- [x] Split inferred mixed Austrian disposals at the wallet's Neu balance
  and quarantine unfunded designations. See [the engine contract](docs/reference/tax-engine.md).
- [ ] Decide the Austrian treatment of a Neu swap's fee basis. The pool drops by
  amount plus fee, but only the amount's basis is carried, so the fee's share
  is neither realized nor carried. Needs legal review before any change. Done
  when the reviewed treatment is recorded in
  [the Austrian handoff](docs/austrian-handoff.md) and an engine fixture pins
  it, whether the review keeps today's behavior or changes it (a change also
  needs a stale migration).
- [ ] Stop parsing user description text as Austrian notes markers, as plan 20
  phase 5's first change. The engine composes each event's and move's notes
  from typed facts and appends the row's note, description, or kind, and its
  Austrian rules read markers from the whole text
  (`tax-engine/core/src/ledger/describe.rs`), so a user's `at_regime=`,
  `at_pool=`, or `at_swap_link=` token can add, duplicate, or conflict with
  the engine's markers. Paired user `at_swap_link=` tags on a Neu sale and a
  receipt of another asset give a swap carry under `moving_average_at`, and a
  consulted duplicate or conflicting marker aborts the report (goldens
  `at-usertag-*`). Done when the rules read typed markers built from the
  engine's own facts, and a stale migration marks Austrian profiles stale
  whose stored transaction note, description, or kind contains one of the
  three tokens. Importers write all three columns, and plain CSV and JSON
  imports copy `kind` verbatim. A move whose outgoing row has no text gets its
  wallets' labels as notes, but every token contains `=`, which the label rule
  below rejects.
- [ ] Keep transfer-leg quantities exact in the transfer audit. The engine
  returns each move's sent, received, and fee amounts exactly, but the reader
  (Python's `ledger_response.py`, which the native journal pipeline in
  `crates/journals` reproduces) still passes them through
  `float` before `dec()`, as the phase-3 adapter did, which loses msat above
  about 15 significant digits. Exact values change stored `quantity_exact`
  text on most books (`1.0` becomes `1`), so done when the reader keeps them
  and a stale migration marks processed books stale.
- [ ] Reconcile [plan 06](docs/plan/06-austrian-tax-engine.md)'s "Neuvermögen
  from 2023 uses moving average" with the code, which applies the Neu moving
  average to every Neu disposal from 2021-03-01. Confirm against the
  KryptowährungsVO and fix whichever is wrong.
- [ ] Settle the generic Bitcoin rail carry in one pass (plan 20 phase 5). The
  engine keeps the phase-3 fixed-point loop
  (`tax-engine/core/src/ledger/carry.rs`), which reprices BTC↔LBTC
  carrying-value pairs over repeated whole-book passes. Plan 20's
  wait-for-carry rule changes three shapes the goldens pin: a pair blocked in
  an early pass stays blocked although a later pass prices its source
  (`carry-d1-unpriced-peg-in`); a same-instant round trip under moving average
  runs out of passes and keeps a gain on a carrying-value leg
  (`carry-d2-round-trip-moving-average`); and one under FIFO that converges
  today becomes a carry cycle (`carry-d3-round-trip-fifo`). The carry unit
  tests `a_source_short_of_lots_blocks_its_pair_for_good` and
  `carries_that_do_not_settle_keep_the_last_passs_pricing` pin the loop too.
  Done when the rule replaces the loop with a reviewed policy for same-instant
  cycles (error, quarantine, or iterate), the three shapes are listed
  differences, the rail property's exclusion for unsettled carries in
  `tax-engine/core/tests/ledger_properties.rs` is gone, and a stale migration
  marks the books it changes.
- [ ] Quarantine remaining unpaired Austrian swap links, overdraws and cycles. Linked pairs are
  rechecked after blocked legs leave the book. A linked swap-out still
  skips its wallet balance gate, so it can overdraw an
  account the first pass funded from a row the second pass leaves out: within
  the lot engine's tolerance a later sale or move of that asset is
  quarantined as `missing_cost_basis` (goldens `at-pass-b-overdraw-*`), and
  beyond it the report aborts. Two same-pool swaps that depend on each other
  abort too. Done when an unresolvable link quarantines its pair instead of
  aborting, with goldens, the swap properties' shared-failure exclusions in
  `ledger_properties.rs` narrowed to match, and a stale migration for the
  books it changes.
- [ ] Rename the RP2 texts of engine failures. They keep the phase-3 adapter's
  wording byte for byte: the `RP2 cross-asset input validation failed:`,
  `RP2 multi-asset tax calculation failed:`, and `RP2 tax calculation failed
  for asset ...` wrappers (`crates/journals/src/boundary.rs`, `native.rs`), the method
  gate's `Unsupported RP2 accounting method ...`
  (`tax-engine/core/src/ledger/run.rs`), the `RP2 configuration ...` checks
  (`crates/custody/src/ledger_request/config.rs`), the raw-row `TypeError` naming
  `GenericRP2TaxEngine`, and the `rp2_input_validation` error code. Done when
  they name Kassiber's engine, the frozen goldens that quote the old texts
  are updated as a reviewed difference, and the docs and tests that quote them
  follow. Messages the lot engine reproduces from RP2 itself (such
  as the unpaired-marker text) stay as the RP2 fixtures pin them.
- [ ] Relax the configuration label rules RP2's INI file imposed. The request
  builder keeps them with RP2's messages
  (`crates/custody/src/ledger_request/config.rs`): a wallet, profile, or asset
  label containing `, \n \r [ ] = : # ;` fails the whole report, even for an
  unused wallet, and a `%` the INI interpolation cannot read raises
  `InterpolationSyntaxError` (goldens `error-forbidden-character`,
  `error-holder-forbidden-character`, `error-percent`). The engine reads no
  file, so done when the builder accepts every label the engine can tell
  apart, with goldens. Land it after typed-only markers (above): with `=`
  allowed, a wallet label can carry a marker into a move's notes
  (`tax-engine/core/src/ledger/normalize.rs`).
- [ ] Fix the whitespace artifacts of tax-processing labels. The
  configuration checks strip wallet and profile labels, but entries carry
  them unstripped: a label with surrounding whitespace fails the report with
  RP2's `Parameter 'exchange' value is not known` (or `'holder'`), and two
  wallet labels that differ only by surrounding whitespace fail as duplicates
  (golden `error-duplicate-after-strip`). Done when processing strips labels
  consistently or keeps them exact, with goldens.
- [ ] Record the engine and country-rules versions of each journal run (plan
  20, "Provenance"). The engine reports its version
  (`kassiber_tax.engine_version()` and every `ledger` response), but journals
  store neither it nor a country-rules version, which does not exist yet;
  `calculation` records only `"engine": "kassiber_tax"`. Adding them to
  `calculation_json` changes persisted bytes, so decide between a run-metadata
  table and adding them to `calculation` with the first phase-5 stale
  migration. Done when processed journals carry both versions and filed
  reports keep the versions that produced them.
- [ ] Add authoritative Austrian tax fixtures (plan 20 Verification 3): BMF
  worked examples and Steuerberater-reviewed scenarios, starting with plan
  16's salary → savings-wallet case. Needs reviewed sources from the owner;
  done when each fixture cites its source and passes on the engine.

## Tax countries

See [tax countries](docs/reference/tax-countries.md) and
[the US specification](docs/reference/tax-country-us.md).

- [ ] Have a US tax professional review the US country (its rules, vectors
  and a sample book's reports) and record it in the specification; only then
  drop `preview` from its registry entry.
- [ ] Answer the US open questions
  ([list](docs/reference/tax-country-us.md#open-questions-for-a-us-tax-reviewer)):
  local time zone versus UTC, transfer-fee treatment, a review of the
  implemented 2024→2025 transition (`global_then_wallet`, the Rev. Proc.
  2024-28 global allocation by the book's method order,
  [the 2025 transition](docs/reference/tax-country-us.md#the-2025-transition)),
  Schedule C for mining or staking as a business, airdrops,
  BTC↔L-BTC pegs, gifts received (§ 1015 basis), standing-order records,
  Form 1099-DA reconciliation (boxes G/H, J/K).
- [ ] Spain and Japan follow-ups (preview countries,
  [ES](docs/reference/tax-country-es.md#implementation),
  [JP](docs/reference/tax-country-jp.md#implementation)): record a sale's or
  payment's market value apart from its price (rates cache or reviewed
  value) so the art. 35.2 and 70 % checks run on real books, not only on
  rows that carry `market_value` (ES-Q11, JP-Q13); a per-coin Japanese
  method with an effective-from year (JP-R3); a reviewed bridge-acquisition
  marker (JP-R7); the year-handoff workbook, capital-gains CSV,
  cross-check and exit-tax readers on the registry calendar instead of
  UTC for non-Austrian books. Have a Spanish asesor fiscal and a Japanese
  税理士 review their countries and drop `preview`.
- [ ] Give Switzerland's KS 36 inputs (net income per year, financing and
  derivatives declarations, professional trader, canton) a CLI command and a
  desktop form; today they are read from the `settings` row
  `tax_country.ch.ks36:<profile id>` only
  ([CH](docs/reference/tax-country-ch.md#using-it)).
- [ ] Give German books a reviewed airdrop classification
  (`airdrop_service` income, `airdrop_gift`) so an airdrop can be booked
  instead of held, and a way to enter a received gift's donor data
  ([DE](docs/reference/tax-country-de.md#differences-from-the-specification)).
- [ ] Have an Irish and a UK tax adviser review their countries (rules,
  vectors, a sample book's reports), record it in each specification and
  drop `preview`; answer their open questions
  ([Ireland](docs/reference/tax-country-ie.md#open-questions-for-an-irish-tax-adviser),
  [United Kingdom](docs/reference/tax-country-gb.md#open-questions-for-a-uk-tax-adviser)).
- [ ] Give Irish books their settings `losses_brought_forward_opening` and
  `ie_exemption_available` (the layer takes them; books use 0 and the full
  €1,270 until stored).
- [ ] Record what UK books need to stop refusing: a reviewed classification
  of an airdrop received for a service (a kind or marker), and a gift's
  recipient class (spouse or civil partner, charity, other). (UK books
  already require the explicit BTC/L-BTC decision, as Germany's do.)
- [ ] Store a sale's or swap's fiat commission apart from its value, so
  Irish line 1(k) and UK proceeds can be shown before costs and a UK swap's
  fee split 50/50 (GB-FEE-SWAP); the vectors model it, books cannot yet.
- [ ] Order and select journal rows by instant, not stored timestamp text.
  The Austrian regime tracker and ledger walk sort `occurred_at` as text, the
  summary PDF compares it with UTC boundary strings, and the schema-2 summary
  year reads the local date while US Form 8949 reads the UTC date. Every
  current writer stores whole-second UTC (`…Z`), so books agree today; a
  stored offset or fractional second would change lot order, drop a sale
  from the PDF or move it between years (verification of #773, 2026-11-18).
- [ ] Persist the basis a transfer carries in a wallet-pool book, so the
  summary PDF's historical wallet holdings can show each wallet's own basis.
  Transfer legs book no value, so the report averages each asset across
  wallets; a wallet bought cheaper than the others reads at the average
  (verification of #773, 2026-11-18; stored data, needs owner sign-off).
- [ ] Decide whether single-table machine CSVs (capital gains, transactions,
  platform formats) of a preview country carry the preview notice; the
  shared-design reports do, and a notice row would break those files'
  parsers.

## AI tool failure follow-ups

- [ ] Let the assistant and MCP ask for current holdings in the Austrian PDF, as
  the CLI and the desktop can. It changes the export tool's schema and with it
  a recorded chat transcript.
- [ ] Carry MCP tool-failure records from operator-broker child processes
  (paired desktop calls, `mcp serve --desktop`) to the desktop's log ring and
  to later calls on the same connection. Records are per-process RAM today
  (docs/reference/logging.md#ai-tool-failures). This needs an owner decision
  on a broker-to-desktop channel; logs must stay RAM-only.
- [ ] Mention `ui_diagnostics_recent_failures` (and the later read tools) in the
  bundled skill references (`journal-processing.md`, `troubleshooting.md`);
  new text needs owner sign-off.
- [ ] Deferred (edge case): a plan preview whose target is past the
  100-row effects cut produces no failure record; detecting it needs the
  full after-state from the planner.
- [ ] Deferred (edge case): MCP refusals the stdio server or the protocol
  answer before the daemon (a known tool above the grant, an unknown name)
  are not recorded and carry no trace; the refusal text names the cause.
- [ ] Deferred (off-topic): the daemon ring's ordinary request records
  (`request started`/`finished`) carry the caller's request id unfloored;
  failure records already pass it through the secret floor.

- [ ] Deferred (edge case): `ui_journals_quarantine_explain` selects the
  active profile after the turn's book check, like the other journal reads;
  a broker switching books in between could explain the other book's row.
  Passing the frozen scope into journal reads would cover all of them.
- [ ] Deferred (edge case): the explanation bounds its top-level lists but
  not nested compiler details or missing-wallet evidence; no realistic book
  has produced an oversized one.
- [ ] Deferred (performance, unmeasured): explaining a root still computes
  pair guidance for every paired dependent, including those past the
  25-row display limit.

- [ ] Deferred (edge case): the balance trace dates a row by its first
  posting; several postings on one anchor at different times move the
  balance together at the first.
- [ ] Deferred (heuristic): the assistant's checkpoint projection keeps its
  own copy of `checkpoints::PRIVATE_FIELDS` (kassiber-ai does not depend on
  kassiber-wallets); both list the same two fields.
- [ ] Deferred (performance, unmeasured): a narrow balance trace still
  reads the profile's pair contexts, the wallet's checkpoint history and
  chain checkpoints for every wallet.

## Quarantine follow-ups

- [ ] Teach the assistant the owner-attested network-fee residual
  (`pair` with `residual`, `classify_pair_residual`, guided gap
  `classify_residual` with `network_fee`, and the `channel_close` intent;
  [a channel close to your own wallet](docs/reference/custody-components.md#a-channel-close-to-your-own-wallet)).
  The catalog schemas describe them, but
  `crates/ai/skill_references/journal-processing.md` still lacks them: an
  edit changes the verbatim read-tools output, so it needs a golden update.
  The text
  should prefer these, and `channel_close` for a Lightning channel closed
  to an own wallet, to a hand-authored `manual_bridge`.
- [ ] List `classify_pair_residual` among a pair suspense case's
  `supported_operations`. The frozen review-case vectors pin the list, so
  it needs the reviewed regeneration flow and owner sign-off; until then
  the docs say such a case accepts it.
- [ ] Accept a Bull Bitcoin self-custodial wallet's on-chain receipt as a
  `channel_close` sweep. Deferred (edge case): the `bullbitcoin` kind is a
  platform for every row, and telling its wallet export from its exchange
  ledger needs the import's own route evidence.
- [ ] Reuse one active-reference read for a `channel_close`'s shared-leg
  check and its pair authoring. Deferred (off-topic): a performance change
  without a measured problem.
- [ ] Include a gap's attested network fee in the transfer audit
  (`journals transfers list`). A gap's `classify_residual` with
  `network_fee` books a component fee leg, not a pair term with
  `owner_attested_network_fee`, so the audit's fee and `sent_msat` leave it
  out while journal processing books it. Read the reviewed fee allocations
  of gap components there too (Codex review on #937).
- [ ] Give a pair edit's consent card (`ui.transfers.update` with
  `residual`) its own read of the pair's fee, as the pair card has; today
  it shows the stated `expected_network_fee_msat` among the raw arguments,
  which Kassiber holds the write to.
- [ ] Send the assistant consent card's attestable-fee read
  (`ui.transfers.pair_options`) with `App::send_ticket`. Deferred (edge
  case): a book reset clears the read and its id, and no wrong amount
  reaching a card was shown; the card already blocks approval until the
  exact fee is read.
- [ ] Name a refused component compilation in review cases and review-plan
  effects. Held rows (`evidence.compile_failure`) and activating component
  plans (`compile_failures`) already do
  ([why a transaction is quarantined](docs/reference/custody-resolution.md#why-a-transaction-is-quarantined));
  `review cases` and the plan's `before`/`after` do not, because adding the
  key changes frozen Python goldens: `crates/transfers/tests/review_cases.json`,
  `review_plans.json` and the review effects and apply vectors all contain
  compile-failure scenarios. Implementation: project
  `state.custody_quantity["issues"]` through
  `kassiber_custody::quantity::compile_failure` in
  `review_workflow::cases` (per quarantine, by `quarantine_issue_ids`) and in
  `review_effects::effects_without_tax` (outside the economic digest). Done
  when the owner signs off the additive golden diff, the goldens are rewritten
  through their write mode with a test-data lock bump, and
  `crates/kassiber/tests/component_compile_reason.rs` asserts both surfaces.
- [ ] Run the activating component plan's compile check off the daemon request
  loop. `transfers.components.plan` with activation builds the journals of an
  in-memory copy synchronously, so the desktop's daemon serves nothing else
  meanwhile. Measured on 2026-12-05 with a debug build on a synthetic book:
  2,000 rows, draft plan 0.15 s against activating plan 1.0 s; 10,000 rows,
  0.45 s against 4.6 s (a `journals process` there took 3.2 s). Move it onto
  the review worker path (`ReviewPlanJob`, cancellable by a newer preview) as
  `ui.review.plan` does. Done when a status request queued behind an
  activating component preview answers without waiting for the build.
- [ ] Teach the assistant's static texts compile failures, book-wide leg ids
  and `review_operation_failed`. `crates/ai/skill_references/journal-processing.md`
  should say: read `compile_failure(s)` before retrying a component; a plain
  `fee` leg equals the source's recorded fee, and an unrecorded network fee
  the owner confirms is a `reviewed_residual:network_fee` leg; a replacement
  created beside a supersede needs fresh leg ids. The AI catalog's leg `id`
  description ("Stable component-local leg id") invites models to reuse the
  superseded component's ids. The catalog is the recorded Python registry, so
  both change with a golden update. Alternatively, `create`
  could map supplied leg ids onto derived ones as `revise` does, which changes
  stored ids for every create that supplies them (frozen book fixtures name
  explicit ids).

- [x] Resolve shared transactions from wallet evidence, ask about losses
  and receipts, and support reviewed batch answers and undo. Carry the
  owner's principal through resolved rounds in the report. Cover both
  ends of the sale deposit and the missing-wallet bridge in the
  [Core and Electrum story](docs/reference/testing.md#coinjoin-proof-of-funds-story).
- [x] Describe received Payjoin and shared-transaction review in the
  assistant references and tool catalog.
- [ ] Bump calculation semantics to 11 for settled replaced spends. Journals
  an older build processed keep a stale `conflicting_spend` quarantine for a
  transaction a confirmed spend replaced until the next input change or
  `kassiber journals process` ([quarantines](docs/reference/tax.md#quarantines));
  it fails closed, so it was left out of #807. Done per
  [database compatibility](docs/reference/database-compatibility.md): the
  version moves to 11 and a one-shot migration requires 11 for books with a
  persisted `conflicting_spend` quarantine. Measured blast radius (2026-11-22):
  the new audit row lands in ~126 checked-in routing-ports and black-box
  transcripts, the v10 stamp is pinned in ~16 checked-in test books and ~30
  frozen test-data vector sets (journals, transfers, reports, wallets,
  workspace) without a write mode.
- [ ] Let the compatibility Electrum route retract replaced transactions as
  the Esplora route does. Journals and readiness now settle a transaction a
  confirmed conflicting spend replaced ([quarantines](docs/reference/tax.md#quarantines)),
  but the row stays stored at `1970-01-01T00:00:00Z` because the observer keeps
  no history membership to withdraw it from (regtest RBF probe, 2026-11-21).
  Its Liquid counterpart still writes `confirmed` from a server time without a
  positive height; custody does not trust that (it reads the stored history
  height), but the stored status is wrong. The overview's
  `fiat.completeness.missingPriceCount` (`crates/workspace/src/overview.rs`)
  still counts the replaced row; report readiness and rate coverage do not.
  Readiness also derives the replacement only from the missing-price row's own
  status: when an older confirmed observation of a txid lacks a price and a
  newer unconfirmed one is priced, rate coverage still asks for a price the
  journals never book. Derive the replaced set from the full observation
  chronology, as the hold stage does, before filtering missing-price
  candidates (`crates/journals/src/loader/direct.rs`; Codex on #807).
- [ ] Offer a user-triggered "reprice from market rates" for
  `price_currency_mismatch` rows. A book whose currency changed holds every
  row priced in the old currency ([quarantines](docs/reference/tax.md#quarantines));
  today only a per-row price override in the book's currency releases one,
  and no step converts prices automatically. The action prices held rows
  from cached `<asset>-<book currency>` rates where the pair exists (BTC-EUR
  and BTC-USD today), names the rows it cannot price (CHF, GBP, JPY books),
  binds to the book and input version, and runs only on the user's explicit
  confirmation, never on a currency change itself. Done when the CLI, the
  desktop and the AI tool surface offer it behind the usual plan/consent
  gates, both runtimes produce the same stored prices, and a held row it
  cannot price stays held.
- [ ] Read raw transaction prices in the book's currency in the desktop's
  remaining raw-price views. The transaction list carries each row's own
  `fiat_currency`, and the portfolio series already reads a price in another
  currency as none, but the transaction list's fiat-magnitude sort
  (`ui_snapshot._UI_TRANSACTION_FIAT_MAGNITUDE_SQL`) and the transfer-pair
  rates (`out_fiat_rate`/`in_fiat_rate`) still use such prices. Done when
  those readers use `pricing.price_in_book_currency_sql` as the report
  fallbacks do, in both runtimes.

- [ ] Cover every synthetic projection-row prefix in a Rust projection-id
  guard test. Plan 20 phase 4 deleted the pre-custody normalizer branches no
  finalized row can reach from the product, and the request builder
  (`crates/custody/src/ledger_request.rs`) refuses their shapes
  (`non_synthetic_row_id`, `shared_pair_leg`). The Python guard
  (`test_every_projected_row_id_is_synthetic_and_pairs_are_edge_disjoint`)
  compiled one fixture, whose rows are all `custody-tax:`, and went with
  pytest. Done when a Rust test covers every synthetic transfer-id prefix and
  pair edge-disjointness.
- [ ] Keep pricing from adding quarantines. A quarantined sale or move uses
  none of its wallet's coins, so pricing an earlier purchase can let it book,
  and a later move or sale then runs short. The short spend can also be a
  later Bitcoin rail pair's source, which the generic carry then blocks
  (`bitcoin_rail_carry_basis_unresolved` on both legs). Plan 20 requires that
  pricing an unknown lot never adds a quarantine; the engine keeps today's
  behavior (goldens `generic-pricing-releases-a-sale-*` and
  `carry-pricing-releases-a-sale-*`, and an explicit exclusion in
  `tax-engine/core/tests/ledger_properties.rs`). Done when the phase-5
  inventory change removes the exclusion, with a stale migration for the books
  it changes.
- [ ] Tell the owner when `ownership_transfer_source_missing` points at an
  address beyond the wallet's synced depth (the ownership index derives deeper
  than the sync gap limit) and offer that wallet's scoped rescan; done when the
  quarantine row carries the used index and the rescan is a user action.
- [ ] Bound `ui.journals.quarantine` and `ui.journals.quarantine.groups` for
  very large quarantines: page items in SQL and compute the whole-book groups,
  counts and assumptions with aggregate queries; done when the first page no
  longer parses every stored row.
  Carry downstream rows (`at_swap_basis_carry_unresolved`,
  `bitcoin_rail_carry_basis_unresolved`) and `basis_provenance_incomplete`
  should record their causal transaction ids so the root is exact.
- [ ] Let the owner confirm presumed disposals in bulk (an outbound
  `kind_override` operation in `review plan/apply`) and show per-wallet
  history coverage; decide whether custody-gap review leaves the developer
  gate.
- [ ] Surface already-reviewed same-asset pairs whose legs carry different
  observed txids (the matcher no longer suggests them, but pairs authored
  before the fix stay active) for the owner to look at. Different txids are a
  hint, not proof: a hop through an untracked wallet also has two, so
  unpairing stays the owner's choice per pair. Done when such a pair is listed
  on its own with that hint, not only as evidence on a suspense.
- [ ] Keep sales grouped under their one unpriced receipt while its price is entered but the journals are not rebuilt yet; the badge counts them one by one until then.
- [ ] Group those sales also when the wallet holds priced coins and some of them are held as `basis_provenance_incomplete`.
- [ ] Give the rule for one missing price (`review_cases/missing_price.rs`) its own mutation catalog entries.
- [ ] Let the preview of a batch of exact matches open the single pairs, not only the routes and totals.
- [ ] Link the exact matches of the automatic run in one step, as a reviewed batch does; it still activates pair by pair.
- [ ] Decide whether receipts behind a custody basis barrier stay held: their
  own basis is their market value, but the pool timeline is cut at the
  barrier. Done when the policy is written down in the tax reference and the
  barrier follows it.
- [ ] Show journal staleness once in the shell: the bell and the sidebar now
  share the Review count, but the bell still keeps standing "needs processing"
  and "to review" items, staleness has several verbs ("Process", "Reprocess",
  "Recalculate", "Process ledger"), and a book with any quarantine shows the
  first-sync card on every refresh. Done when the bell carries events only and
  one verb is used everywhere.
- [x] Group exact transfers in Review, preview selected matches across pages,
  and ask about individual exceptions one at a time. Smart Import and Review
  link to each other. See [desktop](docs/reference/desktop.md).
- [ ] Finish folding the old review pages into Review and its neighbours: the
  sidebar's Tools group is gone (its pages sit under Extras), but paired-transfer
  history still lives on Transfers rather than as a Transactions
  filter and matching rules are not in book settings yet. [Search](docs/reference/desktop.md)
  now finds matching wallets for a Bitcoin address and opens recorded
  transactions by txid. Full txid ownership analysis remains in Reconcile.
- [x] Give held own-wallet sends a next step that can fix them on Review. The
  quarantine catalog files `recorded_transfer_authority_conflict` and the
  `ownership_transfer_{amount,conservation}_mismatch` reasons under
  `needs_decision` with `pair_transfer` first, and leads with
  `restore_pairing` (`dismissal_id`) when an active dismissal names exactly
  the held row's pair (see [custody resolution](docs/reference/custody-resolution.md#why-a-transaction-is-quarantined)).
  Review identifies the unlinked transfer and offers Link it back
  (`ui.transfers.dismissals.delete`) and Link it to a different receipt (Link
  manually on Transfers), and drops the sync it cannot answer with.

## Imports, source evidence, and wallet workflows

- [ ] Check **Connect to Wasabi** against a real Wasabi 2.8 on Linux, macOS and
  Windows. The tests use a stand-in built from Wasabi's public source.
- [ ] Reading a history from Wasabi holds the daemon's request loop for up to
  100 seconds when Wasabi hangs. Move it to a worker.
- [ ] Two entries of one wallet, both in use, that each hold transactions the
  other lacks: a spend only one of them has can miss the lots of a receipt that
  counts in the other. It stays in review (`insufficient_lots`) and reports
  wait. Giving a group one lot pool in the journals would solve it.
- [ ] Merging a wallet into a book with 100,000 journal postings takes about
  10 ms per dropped transaction, because `journal_quantity_postings` has no
  index on `transaction_id`. Undoing an import and deleting a wallet pay the
  same.
- [ ] Repair synced wallets into which an older version imported a Wasabi
  bundle: `source_format="wasabi_bundle"` hides their synced coins.
- [ ] Recognise BTCPay wallets that are also in the book by file or key; the
  [recognition](docs/reference/chain-observers.md#one-wallet-that-arrived-twice)
  leaves them to the BTCPay rules.
- [ ] Suggest wallets found in the default folders of Sparrow, Electrum and
  other wallet apps, on a press and with the same up-front notice as Wasabi.

- [ ] Testnet4 follow-ups ([book networks](docs/reference/book-networks.md#testnet3-and-testnet4)):
  chain analysis (`chain-analysis … --network`, graph queries, labels, watches,
  acquisition, PSBT reads and the assistant's graph tools) still refuses
  `testnet4` (owner decision pending): its network lists are pinned by frozen
  goldens (`analysis_watches.json`, the AI
  `vectors.json`, then the MCP `registry.json`), and acquisition's `genesis()`
  allowlist leaves `testnet4` out although `kassiber_chain::genesis` has its
  hash; and a bare `tpub`/`upub`/`vpub` pasted without
  an explicit network is labelled `test` (testnet3) by `ui.wallets.create` and
  script-type detection, so in a testnet4 (or signet/regtest) book the desktop
  should pass the book's bound network instead of leaving it to the key prefix;
  Esplora and compatibility-Electrum sync trust the backend's saved network
  (as for signet and testnet3 before testnet4): verifying the endpoint's
  genesis block there adds a request to every such sync and its recordings;
  a BTCPay store's `tb1` methods (which BTCPay names `test`) cannot be
  mapped onto an already tracked testnet4 wallet, because `network_compatible`
  turns off `existing_wallet` with the balance imports: that action only
  attaches provenance, so it could stay open once the store's chain is checked
  (its node's genesis block), while the balance imports stay refused.
- [x] Lead a bank statement or public wallet export found by Smart Import to its
  own review, and name Sparrow's own wallet file without opening it
  ([Smart Import](docs/reference/smart-import.md#statements-and-wallet-files)).
- [x] Let Smart Import ask instead of refusing: every recognized export joins the
  plan, known skipped rows are counted, and each undecided file names what it
  needs ([decisions](docs/reference/smart-import.md#decisions)).
- [x] Let Smart Import decide repeats by itself: the same coins stay out, partly
  matching rows are held for review, tax tools fill gaps account by account, and
  one Undo takes back the whole drop
  ([rules](docs/reference/smart-import.md#what-kassiber-decides)).
- [x] After a tax export, Smart Import and exchange syncs count missing
  transactions even inside the exported period. Match withdrawals across fee
  conventions and [keep genuine conflicts for review](docs/reference/exchange-contract.md#after-a-tax-tool).
- [x] Apply the same checks to [direct exchange file imports](docs/reference/imports.md#cross-source-checks-for-direct-files)
  (`wallets import-*` and the source's setup).
- [x] Keep [whole file import receipts and Undo](docs/reference/imports.md#whole-import-history)
  across locks and restarts using the book's encryption setting, with a guarded preview.
- [ ] Hold a swap the book may have for review instead of leaving it out by name,
  which needs a pair that can wait for its legs to be included.
- [ ] When the exchange's own data matches a tax tool's rows one to one, exclude
  the tool's rows in the same transaction.
- [ ] Read older years of an exchange known only from a date, only with an exact
  opening balance.
- [ ] Fill empty comments from a tax tool, without its tax marker tokens, and show
  type differences in Reconcile without applying them.
- [ ] Read Coinpanda's documented CSV. Verify Koinly history and bulk-edit
  layouts against original exports, including two-wallet transfers.
- [ ] Keep a tax tool's lots and cost basis as evidence only.
- [ ] Read Ledger Live exports with a filled `Account xpub` column.
- [ ] Read UTF-16 exports with a byte order mark. Latin-1 needs an owner decision.
- [x] Read Kraken's `ledgers.csv` through the API's ledger mapping, including
  the 16-column layout. Verify identical IDs and one booking across both import
  orders. See the [BittyTax importer survey](docs/plan/24-crypto-assets.md#bittytax-importer-survey)
  for other missing formats.
- [x] Read Coinbase retail activity with title rows, Coinbase Pro fills,
  selected Binance.US `User ID,Time` transactions and additional
  [Smart Import histories](docs/exchanges/history.md#8-implemented-coverage).
- [ ] Verify those layouts with original exports. Extend split account
  records, internal transfers and localized variants with independent samples.
- [ ] Read Relai and Bison exports, which need real files first.
- [ ] Offer watch-only setup for BitBox and wallet exports missing the
  units needed to import a standalone history.
- [ ] Make 50,000-row exports faster and lighter. A release build plans one in
  about 14 seconds and 1.6 GB, growing with the rows alone, and confirming
  plans it again before it stores it.
- [x] Open a single unfamiliar table directly from the usual Smart Import
  picker or drop target. Keep the explicit preview under Add source. See [Smart Import](docs/reference/smart-import.md#tables-with-matched-columns).
- [ ] Column matcher: offer "between my own" for a row type like `Umbuchung`. Without a sign the
  row has no direction, which a held row needs too.
- [ ] Smart Import, still separate: exports inside a `.zip`, Bitfinex's trades,
  movements and ledgers as one import, and exports priced in another currency
  than the book's.
- [x] Import bank statements (CAMT.053, bank CSV) as source-of-funds evidence:
  exact amounts, masked IBANs, deduped re-imports, rollback, exact unique
  purchase suggestions, accept into a reviewed `fiat_purchase` source, report
  disclosure, CLI/daemon/desktop/assistant surfaces. See
  [bank statements](docs/reference/bank-statements.md).
- [x] Compare a bank payment with the Bitcoin movements around its date, for
  trades between two people without an export, and book it through a review or
  from a statement in the desktop.
- [ ] Trades from bank payments (desktop): 1,000 payments that fit nothing take
  19 s against 8,000 receipts in a release build, again after every refresh.
- [ ] The desktop shows error texts of the core in English, also in German.
- [ ] Booked bank payments follow-ups: `bank-lines accept` still takes a booked
  line as evidence for another purchase; and a sync that corrects the stored
  amount recalculates the total from the rate, which changes a total that was
  paid (the same for totals typed by hand).
- [ ] Bank statements follow-ups: a desktop rollback action, and Windows-1252 decoding beyond the Latin-1
  fallback; the CAMT `EndToEndId` as line identity when `AcctSvcrRef` is
  absent (two such transfers on one day and amount refuse today as
  `bank_statement_line_conflict` when imported apart); an explicit CSV
  delimiter for positional column maps (punctuation in a description can pick
  the wrong one, which refuses the file as `bank_csv_ambiguous_delimiter`);
  and an accepted-decision filter for `bank-lines list`, so the desktop's
  accepted evidence does not rest on the newest 5000 outgoing lines. A durable
  stale-decision marker (or the review-bound facts kept on the decision), so a
  keep-decisions reset no longer has to refuse
  (`book_reset_withheld_bank_decisions`) while a `changed` reservation
  withholds an accepted bank decision (Codex #788).
- [ ] Bank statement cases now refused, to build only on demand (dropped in
  the 2026-11-14 size pass): MT940 files; splitting CAMT batch entries into
  their `TxDtls`; fee-tolerant (within 3 %) and split/merge (one transfer for
  several purchases or the reverse) suggestions, today listed as
  `no_exact_amount` and accepted by hand; currency symbols, space/apostrophe
  grouping, parenthesized negatives and UTF-16 in bank CSV; the column-map
  `header_row` option; copying the statement file onto the accepted source;
  masking own non-IBAN account numbers inside bank free text; and network
  partitions of books holding statements.
- [x] Balance checkpoints ([balance checkpoints](docs/reference/balance-checkpoints.md)):
  the `balance_checkpoints` table, exact comparison with the wallet's journal
  quantity postings (matches / differs / unknown), `api` checkpoints from the
  balance the exchange contract already reads in a sync, chain and Core
  Lightning node checkpoints derived from stored sync state, manual entries,
  CSV import/export, `wallets checkpoints` and `ui.wallets.checkpoints.*`, the
  desktop balance checks (a wallet page's Status card row, the list on its
  Details tab), the wallets
  list mark, one Needs attention row, a readiness warning, and the assistant
  tools `ui_wallets_checkpoints_list|add|remove`
  ([AI](docs/reference/ai.md#balance-checkpoints)).
- [ ] Balance checkpoints from imported files: the last row's running balance
  as a `file` checkpoint at that row's time. Importers with such a column:
  the Kraken ledger CSV (`balance`), Strike and Bull wallet statements, and a
  generic ledger with a mapped balance column. Done when each importer stores
  the checkpoint in its import savepoint, scoped by asset, with a fixture.
- [ ] Desktop balance checks: mark differing checkpoints on the wallet's
  balance history chart, offer the CSV import/export on the card, and attach
  a newly uploaded statement to a manual checkpoint.
- [ ] Kraken and Coinbase syncs read no balance, so they store no `api`
  checkpoint. Reading one (Kraken `Balance` needs the Query funds key
  permission) is new egress and needs its own consent review.
- [ ] Other crypto assets per [plan 24](docs/plan/24-crypto-assets.md).
  Done: the foundation (`asset_scope`, the skip tally, exact units, swap
  pairing), Bitpanda, Kraken, Binance (without spot trades, which Binance
  serves only per market; the sync result says so), Coinbase, CoinTracking
  and Blockpit exports, the desktop toggle (exchange card and import result),
  the per-asset overview backend, the asset check before a new provider
  wallet's first import (Add connection: provider files and read-only-key
  exchanges; other crypto is kept without a question since 2026-12-24), and the importer triage: Binance
  supplemental, Ledger Live and Coinfinity CSVs follow the scope, generic
  CSV/JSON and BTCPay rows are screened against it, and the bitcoin scope
  refuses a Coinbase convert's BTC leg. The summary PDF's BTC fee and
  transfer volume count Bitcoin rows only, a correction that also reaches
  BTC-only Liquid books: an issued asset (USDt) there now has null sats and
  leaves the BTC volume instead of adding its raw units. The desktop app lists
  other assets in its Holdings by Asset card. Open: the desktop's per-asset
  transactions and wallets views, Binance spot trades (the user
  would have to name markets), Ledger Live sends of another asset with a fee,
  or with only a fee (refused: the export does not say which asset pays a
  token's fee), the
  bitcoin scope telling a Coinbase convert against fiat from one against
  crypto (both refused today; the crypto scope reads both legs),
  and an assistant tool that sets a wallet's asset scope under the usual
  consent (AI tools must not see wallet configuration, so it needs its own
  narrow tool). Bitvavo, Bitstamp, Bitfinex and Bitcoin.de are connected (API
  and CSV; see their pages for which assets each reads). Then further sources
  from the Rotki survey: Bison and Crypto.com App (CSV; need
  real samples), Revolut, Nexo, KuCoin, Bybit and OKX.
- [x] Relai order CSV ([spec](docs/exchanges/relai.md)) and Trade Republic
  transaction CSV, crypto rows by ticker ([spec](docs/exchanges/traderepublic.md)).
- [ ] Confirm both with a real file: Trade Republic's Bitcoin transfers, card
  payments and Saveback in Bitcoin, and a sale by an Austrian customer (`tax`);
  Relai's payout delay and Lightning payouts.
- [ ] Order CSVs that price existing payments (Relai, Pocket Bitcoin,
  Coinfinity, Bull Bitcoin; `exchange::enrich`): two orders that fit the same
  payment both price it and the later one wins. Hold them as ambiguous and
  keep the price of an order that already has the payment.
- [ ] The same imports in full mode from the desktop go to the wallet with the
  provider's name. Send the chosen wallet, so a renamed one is found.
- [ ] Trade fees in Matches: a payment observed on chain keeps its own raw
  data, so an order that prices it shows the total without the fee split.
- [ ] Trade Republic: refuse an export whose `account_type` differs from the
  rows the wallet holds. Today only one file with both is refused.
- [x] Match ID-less export versions across changes to decimal padding,
  row order and equivalent timestamp offsets. Preserve the observed number
  of payments, the correct price per payment and complete swap groups.
- [ ] Re-importing newer exports ([imports](docs/reference/imports.md#re-importing-a-newer-export)).
  Done: re-identified rows (an id column or date format changed) and
  same-id corrections refuse until the user answers `--changed-rows
  skip|import` (desktop buttons in Add connection and the exchange card),
  `corrections_ignored`, `updated` named by every format, identical ID-less
  generic/River rows kept apart compatibly. Open: the choice for `wallets
  sync` of a file wallet and for the assistant's attachment import (both
  refuse), taking the export's values without a rollback, the asset choice for
  the exchange-evidence imports (Coinfinity, Binance supplemental), and a
  desktop link from Bitcoin.de's partial-statement refusal to the import
  runs and a cancel button for the file asset preview.
- [ ] Bisq and `--changed-rows` (owner decision pending): `wallets import-bisq`
  has no `--changed-rows`, so a Bisq import that the re-import check refuses
  (`import_changed_rows`) can be answered only from the desktop, which sends
  `changed_rows` for every format.
- [ ] Desktop "import again" for Bisq (owner decision pending): the saved
  re-import keeps only the file path, so re-importing a Bisq source refuses
  for lack of the Funds > Transactions export and the time zone.
- [x] coinos v3 history CSV (`wallets import-coinosv3`, wallet kind
  `coinosv3`; [coinos v3](docs/reference/coinosv3.md)): Spending (Ark) rows
  book, Savings rows are left to a descriptor wallet of the zpub, coins spent
  elsewhere are held for review. Open: a real export to confirm the
  docs-only row types; an exact board/offboard/exit rule against the Savings
  wallet's observed transaction (today both legs are held for review; the
  export omits the board service fee); a receive later relabelled or hidden as a Lightning receive's coin
  between two exports ([spec](docs/exchanges/coinosv3.md#7-open-questions--follow-ups)):
  the possible-duplicate hold matches one earlier receive of the same
  amount, so a Lightning receipt whose coins arrived separately (several
  smaller receive rows in the earlier export) still books twice; a
  Lightning receive through a coinos name exports only its coin id, so it
  never links by payment hash (offer an amount-and-time suggestion in
  review, or ask coinos to export the registrar's `lnHash`); a folded
  receipt whose replacement row moved its time (Ark `receive` at 10:00,
  later `ln-receive` at 10:04) falls outside the new export's date range,
  so the earlier receipt is kept beside the replacement and books twice
  without a hold (Codex review on #969).
- [x] Authenticate Coinbase App requests with CDP ECDSA keys and a fresh
  ES256 JWT per attempt. Check settlement before booking trades and income.
  See [Coinbase](docs/exchanges/coinbase.md).
- [ ] Coinbase follow-ups (2026-12-01, [Coinbase](docs/exchanges/coinbase.md#known-gaps)):
  admit Coinbase to the exact txid rule's platform kinds; share one predicate for
  "inside Coinbase" between the importer and custody (both read
  `off_blockchain` and the user/account/email counterparty today, review
  R1-STD-07); index the re-sync's stored-id lookup (`json_extract(raw_json,
  '$.id')` per movement scans the wallet's rows; benchmark a large wallet,
  R1-BUG-03).
- [ ] Price provider-reported crypto-to-crypto swaps without a Bitcoin leg.
  Bitpanda, Kraken, CoinTracking and Blockpit state no fiat value for a swap;
  a swap with a Bitcoin leg is now valued from the cached BTC rate
  (counter-leg pricing, [plan 24](docs/plan/24-crypto-assets.md)), and
  journals hold the others in review (`at_swap_link` in Austria,
  `missing_spot_price` elsewhere) until the user prices both legs. Options:
  per-asset rate sources (the rates crate is BTC-only) or a provider value
  with a confirmed meaning (Bitpanda's `trade.to_eur_rate`).
- [ ] Per-asset scale for large-supply tokens (SHIB, PEPE, BONK, BTTC): a
  row holds at most about 92 million units at 10^-11, so one such row stops a
  sync. Designed, not built, in [plan 24](docs/plan/24-crypto-assets.md#per-asset-scale-design-not-implemented);
  needs the owner's decision on the released-Python exception.
- [ ] Never value a past date with a later price: without a usable transaction
  price before the date, `historical_portfolio` (`summary_pdf.rs`) falls back to
  the newest one of all.
- [ ] Keep historical valuations of an unpriced asset unknown: the balance
  history (`crates/reports/src/history.rs`) still falls back to a zero rate
  where the portfolio and summary now report `null`.
- [ ] Describe per-asset quantities in the AI catalog's amount fields
  (`crates/ai/src/data/catalog.json`), keeping sat/msat labels to Bitcoin.

- [ ] Extend [exact exchange withdrawals and deposits](docs/reference/custody-resolution.md#exchange-withdrawals-that-name-their-txid)
  past Strike, River, Bitfinex, Bitcoin.de, Kraken and Binance (Kraken's
  funding-status txids and Binance's on-chain rows since 2026-11-30).
  Coinbase rows have a chain identity from `network.hash` since 2026-12-01
  and link exactly under the shared platform registry, except rows held as
  `coinbase_movement_repair_required`. rotki's importers read the Kraken ledger and
  Binance withdrawal amounts the same way (amount moved, fee apart); a
  gross row of either would still stay held.

- [ ] Follow-ups to [exchange movements without a txid](docs/reference/custody-resolution.md#exchange-movements-without-a-txid)
  (amount-and-time links, 2026-12-01): describe `exchange_amount_time_unique`
  and `exchange_transfer_ambiguous` in the AI reference
  `crates/ai/skill_references/journal-processing.md`; let the desktop's ambiguity card
  offer the named candidates directly instead of the generic matching tools;
  a deposit funded by sends from several owned wallets in one transaction
  stays unmatched, and the exact-txid rule ignores `_kassiber_fee_included`
  (such a row keeps its hold). From the PR #883 review: prove one ambiguous book
  across CLI, daemon, desktop and AI projections, and carry the candidate
  ids into the quarantine's normalized `evidence`, not only `detail`
  (R1-STD-04). A Kraken row whose funding status was not read still cannot
  be told from a Lightning funding (marked only when the status lists it).
  From the PR #891 review (exchange link hardening): generate the store's
  SQL platform and movement kind lists from custody's registry instead of
  pinning the written-out copy with a drift test (R1-STD-03); describe the
  shared registry, the named-address veto and the day window in the AI
  reference, and prove one book across CLI,
  daemon, desktop and AI projections (R1-STD-04); give the receipt/deposit
  match a named type instead of `(outputs, spent scripts)` (R1-STD-05).
  From the PR #893 review: describe fee-inclusive and split withdrawals
  without a txid (the lower of 1 % and 100,000 sat; dismissing one split
  leg removes the candidate) in the AI reference (R1-STD-03); prove a linked fee-inclusive withdrawal and an ambiguous
  split across CLI, daemon, desktop and AI projections (R1-STD-04); name
  the (row, observation) receipt pair instead of a tuple (R1-STD-05); verify
  the Binance statement importer's `_kassiber_fee_included` rows end to end
  once that branch lands (R1-SPEC-04); a third wallet's zero-value row
  carrying the split payout's graph holds every receipt of it as
  `canonical_event_leg_invalid` (quantity stage, report-blocking) before
  any link forms, while the withdrawal books a presumed disposal beside
  them: hold the withdrawal too, or let such a placeholder not invalidate
  the event (R1-SPEC-03).

- [ ] Follow-ups to [recorded counterparts](docs/reference/custody-resolution.md#recorded-counterparts)
  (2026-12-01): a well-formed address only one side names cannot veto a
  file receipt (no outputs to hold it to); Wasabi stores a send's balance
  change with zero fee, so a fee-bearing send is never the exact
  counterpart of the platform's credit (recover the fee first); a file row
  duplicating an observed receipt's txid still keeps the exact-txid rule
  from forming its row match (pre-existing: `recorded::detect` needs one
  row per side).

- [ ] Follow-ups to BTCPay Bark links under the exchange rules
  ([custody resolution](docs/reference/custody-resolution.md#exchange-withdrawals-that-name-their-txid),
  2026-12-05): Ark payments between two of the owner's Bark stores
  (`ark-send` names no outpoint, txid or payment hash) stay unlinked until
  Bark exposes an exact key; an on-chain send between two Bark stores, and
  a Bark row against a platform row naming no txid (amount and time), stay
  held or unlinked by design; Bark Lightning payments to or from the
  owner's own Lightning node (same payment hash) still book as a disposal
  and an acquisition (exchange Lightning links match platform rows only);
  describe `bark_txid_exact` deposits and splits in the AI reference.

- [ ] Follow-ups to the
  [Lightning result](docs/reference/lightning-opsec.md#the-lightning-result)
  (2026-12-23):
  - An HTLC still open when LND force-closed a channel counts as returned
    even if the peer claimed it; LND's `resolutions` list tells the two apart.
  - Core Lightning's `autoclean` removes old forwards: the ledger's routing
    income for those days can shrink on a later sync, while the report keeps
    the larger amount.
  - A cooperative close fee-bumped by LND may charge the mining fee to the
    side that did not pay it.
  - LND's own on-chain wallet is counted in the node's balance but its
    transactions are not booked.
  - phoenixd and NWC wallets have no result or channel list.

- [ ] [Platform bindings](docs/reference/custody-resolution.md#platform-bindings)
  (2026-12-02): the binding is set with `wallets update` and the daemon's
  `ui.wallets.update` only. The root rule puts new book functionality in
  the AI tool surface behind the plan/consent gates, but AI tools never
  touch wallet configuration (`desktop_boundaries.rs`
  `asset_scope_toggle_stays_out_of_ai_tools`); the owner decides whether a
  consent-gated binding operation joins the assistant's plans. The desktop
  wallet settings have no binding field yet (en+de when added).

- [ ] Follow-ups to [exchange Lightning payments](docs/reference/custody-resolution.md#exchange-lightning-payments)
  (payment-hash links, 2026-12-01): describe `exchange_lightning_hash` and
  `exchange_lightning_hash_ambiguous` in the AI reference; Phoenix outgoing payments link only
  once its importer stores the net amount (#894; add a real-format Phoenix
  send integration test, one transfer plus one payer fee, once both are
  stacked); a hash a generic file import of an earlier build filled onto
  an adapter's row still reads as the adapter's (no stored provenance says
  otherwise; R2-SPEC-01 residue; BTCPay ledger and Bark hashes are
  row-bound since 2026-12-05); a BTCPay
  CSV/JSON-imported row the sync later fills reads as self-reported
  (R2-BUG-01, fails closed); Kraken and Binance importers write no payment
  hash (their Lightning rows carry only `normalized_network`), and 21bitcoin
  none either; rows imported
  before import batches were recorded read as self-reported; share one
  constructor for the ambiguity and dependency hold payloads of the
  amount-and-time and payment-hash rules (PR #888 R1-STD-05); the
  `exchange-lightning-hash-v1` selection compares `lower(trim(...))` hashes,
  which the raw `payment_hash` index cannot serve, and a book it does not
  select runs it again on every open (R1-BUG-01; `own-lightning-hash-v1`
  groups its read but also reruns in an unselected book). Own-wallet links
  (2026-12-05): the evidence reason stays `exchange_lightning_hash` for
  stored decisions; the bark on-chain provenance loader
  (`bark_sync_provenance` in `crates/journals/src/loader/direct.rs`) still
  skips `source_mode == "payment_ledger"` while BTCPay stores `"payments"`
  (left to the Bark worker).
  Own-wallet payment-hash follow-ups from the #964 review (2026-12-06):
  admit a Lightning file receipt in a `custom` wallet (R1-SPEC-05); a
  regression for a native HTLC claim plus a competing Lightning receipt
  (R1-BUG-02); a hashless node refresh re-stamping a file row that keeps
  the file's hash (R1-SPEC-02); strip tabs and NBSP like custody in the
  `own-lightning-hash-v1` selection SQL (R1-STD-03); avoid the quadratic
  edge scan for one hash on many rows (R1-STD-04); the AI journal-processing
  reference's dismissal guidance for own-wallet links (R1-STD-07). Round 2: group own-wallet rows by their resolved
  network (row, else the bound book's) so an explicit-signet wallet and a
  networkless one in a signet-bound book link (R1-SPEC-03/R2-STD-01); share
  one predicate between the edge and rival scans (R2-STD-03). Codex on
  #964 (P2): a stamped LND or Core Lightning row a loan leg reserves still
  counts as a rival, so a matching receipt elsewhere is held as
  `exchange_lightning_hash_ambiguous` (fails closed, blocks reports); track
  the recorded node rule's own pairs separately from `taken`.
  Codex on #965 (P2): a BTCPay provenance refresh
  (`btcpay::provenance::sync`, `btcpay_records::upsert_record`) that
  changes or drops an already-booked payout's payment hash flips
  `owns_payment_hash` without touching the transaction, so processed
  journals stay current; mark the profile stale when a provenance write
  changes that predicate, with a refresh-after-processing regression.

- [ ] Follow-ups to the [transfer markers](docs/reference/imports.md#transfer-markers)
  (2026-12-01): pass Bitvavo's CSV `Address` and Bitfinex's `DESCRIPTION`
  through as `_kassiber_address` (both are preserved but unmarked); confirm
  how Strike exports a Strike-to-Strike username send and River an untagged
  Bitcoin Activity movement against real exports (both are read from
  source and audit only); let a re-import add markers to stored rows instead
  of requiring a rollback, and a later Bitcoin.de CSV add `BTC-Adresse` to
  payouts the API sync stored (PR #885 review R1-SPEC-03); name the
  provider-kind requirement in the AI reference
  `crates/ai/skill_references/wallets-backends.md` (R1-STD-04); prove the
  wallet-kind refusal across the daemon, desktop and AI projections, beyond
  the wallets crate's file and API tests (R1-STD-06).

- [ ] Follow-ups to fee-inclusive Ledger Live and Phoenix sends
  ([database compatibility](docs/reference/database-compatibility.md#fee-inclusive-ledger-live-and-phoenix-sends),
  2026-12-01): Phoenix does not export a `legacy_swap_out`'s routing fee or
  a liquidity-buying splice-out's service fee, so those stay in the
  principal. Ledger Live has no Liquid accounts; confirm whether an `LBTC`
  row's amount follows the Bitcoin debit convention or restrict the reading
  to `BTC` (PR #894 R1-SPEC-4). A fee repair on re-import shows in the
  immediate `updated` count but the stored run records `rows_updated` 0 for
  these formats, so `imports list` and its AI projection miss it
  (R1-BUG-1). Describe `fee_reading_needs_reimport` in the AI reference
  `crates/ai/skill_references/journal-processing.md`.

- [ ] Confirm the [Bisq](docs/exchanges/bisq.md) formats against a real
  Portfolio > History and Funds > Transactions export, then add Bisq Easy
  (Bisq 2) closed trades as order evidence and a reviewed flow for mediated
  and arbitrated trades, whose payouts Funds > Transactions names. The
  Bisq 1 escrow ledger is pinned from source only.
- [ ] Bisq refusals that could become reviewed flows if real users hit them
  (the slim importer refuses by trade id instead): redating stored legs whose
  escrow dates moved or were read in another `--timezone`; network partitions
  of a book with held or cleared trades (carrying the holds into the
  partition); revising or grouping a pair with a
  provider-stated miner fee; fiat markets outside the shared fiat list;
  altcoin-market trades as crypto-scope swap legs once the multi-asset
  foundation lands.
- [ ] Offer a stored import run's `column_map` as the default for a repeat
  platform export, with review before reuse. Generic mapping already exists;
  this task is persistence/reuse in the next import flow.
- [ ] Extend the assistant's plan-bound attachment import
  (the `attachment_import` operation) from `generic_ledger` to the dedicated file
  formats, each with its own target-wallet and mode rules. Done when a known
  export attached in chat imports through its own importer, not a column map.
- [ ] Identify any remaining rates/manual-adjustment workflow gap against the
  existing surfaces before defining an implementation.
- [ ] Consider explicit CLI bare-xpub script-type detection, reusing
  `detect_active_script_types`. Desktop Bitcoin import now asks for an
  address type locally. Keep pinned script types available, backend
  scope explicit, and fallback behavior documented when no history is found.
- [ ] Build the dedicated commercial reconciliation queue/workbench on the
  existing BTCPay provenance/document APIs; transaction detail already shows
  suggested payments/payouts with confirm/reject review. Scale reviewed
  suggestion resolution without duplicating balances.
- [x] Paginate dense source-of-funds PDF diagrams, cross-reference the
  evidence and reconcile the target without overlapping level valuations.
- [x] Apply a shared PDF and workbook palette, link PDF sections and evidence,
  and show proportional wallet flows on compact graded source-of-funds routes.
- [ ] Improve the interactive source-of-funds graph after real-user feedback.
  Preserve the existing editor and reviewed evidence workflow.
- [ ] Add optional configured-backend observations to source-of-funds review
  with an explicit public-backend privacy warning. Keep observations weak
  suggestions until reviewed; reuse the shared acquisition boundary.
- [ ] Drive cooperative Boltz v2 signing paths directly through an official
  client/SDK in the isolated regtest harness. External evidence ingestion
  already exists. Persist only redacted provider/route/principal/status facts;
  missing whole-row evidence stays heuristic/manual rather than becoming exact.
- [ ] Expose `detect_repeating_patterns` through a narrow daemon kind and a
  "Create rule from this pattern?" review action; the pure helper already exists.
- [ ] Support remote Core Lightning nodes with a native commando client
  (BOLT 8 transport plus the commando message types) that carries the rune
  in memory. Commando backends are refused today because `lightning-cli`
  takes the rune only in argv
  ([backends](docs/reference/backends.md#core-lightning-read-only-sync)).
- [ ] Design an opt-in encrypted Lightning evidence vault for proof-of-payment,
  invoice recovery, and audit custody. Keep it separate from normal daemon,
  AI, and diagnostics surfaces; preserve the adapter discard policy in
  [Lightning opsec](docs/reference/lightning-opsec.md).

[Source coverage](docs/reference/desktop.md#sources-live-sync-and-file-snapshots)
(live sync vs file snapshots) is in: the coverage model, import-run file
metadata, persisted exchange sync outcomes, attaching a key to a CSV wallet,
the Connections column and filter, the Coverage card, the key-or-file choice,
the shell notification, the Reports warning, and the title-bar exchange sync.
Remaining:

- [ ] Carry source coverage in `ui.report.blockers` (as a warning that keeps
  `ready`) once it takes a period; goldens pin today's payload. The assistant reads `ui_sources_coverage` meanwhile.
- [ ] Fill `api_history_limit` per exchange module where its API stops
  returning history, so hybrid sources say "CSV covers history before …".
- [ ] Distinguish an identical file from a newer file with no new rows in
  the desktop receipt. Both record a run with the file hash.
- [ ] Publish the Rust-only coverage tools to the MCP registry and AI vectors
  on the test-data branch; the tests compare them in-tree for now.
- [ ] Give the generic exchanges (Kraken, Coinbase) a dedicated CSV
  parser in the exchange-kind wallet, then add `fileSourceId` to their API
  cards; a generic-ledger CSV would land in a second wallet and double-count.

## Desktop and handoffs

- [x] Confirm likely own transfers on the timeline with reasons and tax effect,
  and answer other unexplained payments one at a time, with undo.
- [x] Show likely missing wallets, proven detours and the end of imported data
  on the timeline.
- [x] Follow the coins of a sent payment through unknown wallets on request, and
  say whether they came back, still sit there or moved on.
- [ ] Follow a received payment backwards the same way, and let the assistant ask
  for either behind its usual consent.
- [ ] Pick the other side of an own transfer directly on the timeline instead of
  in the Link manually dialog.
- [ ] Answer several alike payments at once from the timeline.
- [ ] Color timeline payments by reviewed origin (KYC, no KYC, mixed).
- [ ] Bind a timeline Undo to exactly what it saved. A joined detour, a declined
  match and "nothing happened after this date" are taken back by their current
  record, so an Undo pressed after somebody else changed it takes that back too.
- [ ] Decline or undo a transfer in parts as one request. The desktop sends one
  request per part, so closing it in between leaves only some of them changed.
- [ ] Match timeline payments by Bitcoin network as well. In a book without a
  network binding, a mainnet send can be suggested with a regtest receipt.
  Confirming it is already refused.
- [ ] Keep a followed payment's answer when another chain lookup reads the same
  transaction again. That replaces the status it is stored in, and the owner
  has to look it up once more.
- [ ] Keep the timeline's questions while the undo of a declined match waits for
  the next journal run, and count a match confirmed from its receiving side in
  the month it was sent before the list is read again.
- [ ] Reports from the command line show names by default; only the wealth
  exports have `--privacy-mode`. Hide names in every report export unless
  `--include-names` is given, as the desktop does. Done when the CLI, desktop
  and assistant share one default.
- [ ] The report preview scrolls only up to five pages; longer reports lay out
  the whole document again for each page. Keep the finished layout for the
  open preview and serve pages from it.
- [ ] Saving a report lays it out again, so it can differ from its preview.
  Save the previewed document, as the transaction confirmation does.
- [ ] Transaction kinds (`deposit`, `withdrawal`, `buy`) and some wallet kinds
  (`custom`, `address`) print as codes in German reports. Give them labels on
  paper and in XLSX; CSV keeps the codes.
- [x] Browse the filtered transaction timeline and inspect exchange rates,
  matched movements and possible routes in [Matches](docs/reference/desktop.md#matches-and-transfers).

- [ ] Dropdown and menu text fit follow-ups (review of `t3/dropdown-text-fit`):
  the trailing spacer in `kit_menu` and similar rows adds one extra row gap
  (Rune has no `ml-auto`); submenus (`kit_menu` sub path, `Popup::mount_sub`)
  skip the window cap of `ui::popup::surface_width`; the overview menu's
  separators keep a fixed width and its sub-trigger labels still `grow`;
  `custody/kit.rs` `menu_of` sets `.w` on rows while the surface may now be
  wider. Still cut outside dropdowns (German): AI preset
  cards, journals sort button, overview goal value, assistant picker hints and
  reasoning column. In headless scenes `shell.window_w` can stay 0, so the
  network popover (`network`, `overflow-network`) renders at 2 pt.
- [ ] Wallets list quick actions, after "Add to store…" and the row menu: a
  store's own menu "Remove store…" (its routes, mapped links and the wallets
  setup created, with a plan of what goes) and a member's "Remove from store";
  "Archive…" in the row menu once the wallet archive dialog lands; a custom
  manual order (Move up / Move down, kept in the desktop preferences). BTCPay
  setup could offer a connected Lightning node as `existing_wallet` for
  `BTC-LN` (today only `wallets attach-btcpay` / "Add to store…" link it).
- [ ] BTCPay store links follow-ups (review of #1000): Payment methods could
  offer Stop records for a method a wallet takes while its invoice route
  remains (the groups read would need to expose route presence apart from
  `records_only`); the row menu's Remove opens before the page's `status`
  read, so an encrypted book first shows the plaintext challenge until it
  answers (the daemon still refuses the wrong one). Later review of #1000
  (Codex P2, CodeRabbit minor): the ledger sync guard checks only the
  ledger's own backend, not every saved key of the same server, and runs
  before the import's write lock (a link committed in between is not seen);
  Stop records for one method leaves `btcpay provenance sync --all`
  fetching every invoice of a store that keeps another invoice route;
  Remove store stays enabled when the store's only Lightning method belongs
  to an imported wallet; `wallets update --config` can write
  `btcpay_lightning` without the attach checks or its invoice route.
- [x] Import checked BTCPay stores with recommended methods and wallet refresh,
  including a shared wallet when only a later store is checked. Show method logos.
- [x] Trace settled BTCPay orders through unambiguous wallet spends and verified
  transfers in source-of-funds reports, with disclosure controls for references.
- [x] Offer reviewed conversion of an existing Lightning payment ledger
  to full Bark history and normalize payment-ledger roles in store groups.
- [x] Explain Bark settlement on invoice-only Lightning methods in store groups.
- [ ] BTCPay store groups follow-up (Codex P2 on #874): A wallet shared by two expanded stores keeps
  unscoped balance-control keys (`wallets-bal-{key}`, `wallets-bal2-{key}` in
  `crates/kassiber-desktop/src/wallets/list.rs`), duplicate keys the scene
  accessibility check refuses in `wallets-list-stores`; scope them by group.
- [ ] Add `--draft` and `--privacy-mode` to the non-wealth CLI report exports
  (`crates/cli/src/spec_data.rs`, forwarded by `crates/cli/src/reports.rs`).
  The desktop and assistant exports already accept both, and the CLI has them
  only on `reports export-wealth-*`. Needs parser and request regression
  coverage (Codex P2 on #865).
- [ ] Bound the wealth statement's cached-rate lookup (`wealth_fmv` in
  `crates/reports/src/wealth.rs`) to the 24-hour cutoff window in SQL, keeping
  manual-rate precedence. It now loads, sorts and parses a pair's whole history
  for each held asset, twice per desktop export, inside the export's write
  transaction (Codex P2 on #865).
- [ ] Finish hiding the stored placeholder transaction time
  (`1970-01-01T00:00:00Z`) on the remaining surfaces. The CLI table/plain
  output, the desktop transactions table, overview recent activity, wallet
  transaction list, transaction header, search, review case rows, the assistant
  focus label and the activity chart already say "Unconfirmed"/"Unknown"
  (`kassiber_envelope::occurred_at`, desktop `format::tx_date`). Still dated
  1970: the tax narrative and missing-fiat banner sentences in tx detail (they
  need sentence variants without "on {date}"), custody link/unlink cards, held
  and linked-move lists and the 1970 year chip (`custody/`), transfer
  suggestions in review (`out_occurred_at`), SoF target/bank/disclosure rows,
  assistant transaction visuals, flagged-transaction lists in report and export
  views, journal entry lists, and minutes-apart/relative times computed from the
  placeholder. AI tool results still carry the raw value with `conf`/
  `confirmed_at`; goldens pin those reads, so a model-facing hint needs the
  opt-in projection route.
  Also from the #813 desktop review:
  - **Portfolio chart:** it still starts in 1970 in a book without cached
    daily prices. The overview series fallback emits a placeholder-day point
    (`crates/workspace/src/overview.rs`), and `history_bounds` takes it as the
    lower bound, so the 4Y/10Y chips appear. With prices, an unconfirmed
    spend lowers the balance from the first price day. The backend should skip
    placeholder days, or the chart's `build`/`history_bounds` should ignore
    them.
  - **Unconfirmed rows sort as the oldest:**
    - the transactions table's client date sort (`transactions/model.rs`);
    - overview recent activity, where `ORDER BY occurred_at DESC LIMIT 40`
      drops them in books with more than 40 rows;
    - the transactions period chips' `earliest`.
  - **Drift check:** the desktop copies the placeholder constant
    (`format.rs`). Add a test that it matches `crates/envelope/src/occurred_at.rs`.
  - **Labels that ignore confirmation:** the assistant focus label and the
    review root label always say "Unconfirmed". They should pass or receive
    the row's confirmation state, so settled untimed rows say "Unknown".
  - **Wiring tests:** `recent_rows` and review `row_meta` have none.

- [x] Adopt the Rune desktop as the desktop app: moved to
  `crates/kassiber-desktop` (own workspace and lockfile, excluded from the root
  workspace), translations and integration logos in `assets/`, Rune built
  without its default features (no MPL audio decoders),
  `fmt`/clippy/tests in the gate and a macOS/Linux/Windows CI job.
- [ ] Assistant change cards (PR #810 follow-ups): refresh the book after a
  successful Undo even when its conversation was cleared while it ran (the reply
  finds no card and skips `refresh_reads`); resolve each leg's own row before
  rendering an applied pair named by external txids (the reverse-pair view can
  otherwise show the already-linked counterpart); a "Change" action on proposal cards;
  native cards for unpair, dismissal delete, component applies, source-of-funds
  and the chain-analysis consents (quarantine resolve and custody applies have
  theirs).
- [ ] Make the desktop scene check (`packaging/ci/rune-checks.sh --scenes-only`,
  `src/checks.rs`) finish and pass, then run it in CI's "Desktop app" job. On an
  empty `kassiber init` book each Transactions scene waits out
  `transactions::prime`'s 30 s deadline (its reads never settle), so a full run
  takes hours; the scenes after `crash` had never been checked before the
  harness reset the recovery state between renders.
- [x] Ship the Rune app in releases: the prerelease workflow builds it on each
  OS with `crates/kassiber-desktop/packaging/`, under the earlier artifact
  names, so the Homebrew cask and the Linux channels take it unchanged (done
  with the removal of `ui-tauri/`). Still to prove on real installs: an MSI
  upgrade over a Tauri install, and Touch ID unlock from a notarized build.
- [ ] Desktop reply routing left after the #773 sweep: the custody book-switch
  reset (`custody/mod.rs`) still drops the link/unlink preview, rules and
  components queues (only an outside book change, nothing user-started, hits
  it); `wallets/add` pending flags (`preview_pending`, `core_detect_pending`,
  `core_test_pending`, template/export) apply any answer, even after
  `reset_form`.
- [ ] Desktop English left outside i18n (found in the #773 review sweep): the
  terminal-command install errors (`native/terminal.rs`), credential-store and
  managed-settings errors (`secrets/`), assistant status lines ("Stopped by
  user.", "Could not reach the model provider.", the chat export dialog title),
  the mempool backend labels (`settings/model.rs`), "No imported rows"
  (`settings/market.rs`) and the overview's no-data message (`app.rs`). Route
  each surface through `i18n.rs` with en + de together.
- [ ] Desktop file picks read the whole file: the Reconcile comparison CSV
  (`review/tools.rs`) and the generic-ledger import preview
  (`wallets/add/setup.rs`) load a picked file into memory on the UI thread with
  no size cap. The assistant's attachments are bounded (`read_bounded`); these
  need a cap the daemon's import limits agree with, or a path handoff.
- [x] Retire the Tauri desktop: `ui-tauri/` was removed after commit
  `1c8065d4b`; the parity harness (`crates/kassiber-desktop/parity/`) runs
  against a separate checkout of that commit.
- [ ] Two parts of the other-crypto-assets stack have no screen in the desktop app
  yet and stay out of it until one exists: the source-of-funds view's guess that
  a Bitvavo, Bitfinex or Bitcoin.de account is an exchange (the retired Tauri
  app's `txNetwork` in `ui-tauri/src/routes/source-funds/model.ts` at
  `1c8065d4b`), and the secret scanner's exchange qualifier words (its
  `ui-tauri/src/lib/secretScanner.ts`, which would list `bitvavo`; the desktop
  app relies on the backend's redaction instead). Neither changes what the CLI
  or daemon do.

- [ ] Let an agent request a brokered session that the user approves with
  Touch ID on signed macOS builds: allow `operator unlock --auth touch-id`
  without a terminal when explicitly requested, since the biometric prompt is
  the user's action and no secret reaches the caller. Keep enrollment and mode
  changes human-only, document it as the one explicit GUI prompt, and verify on
  a signed, notarized build. The desktop's *Unlock for agents* already covers a
  user who has the book open; this item is for agent-initiated requests
  without the desktop.

- [ ] Finish the localization long tail: deferred report/exit-tax/Lightning
  reporting surfaces, shared enum-to-label helpers, and locale-aware number/date
  formatting. Follow [i18n](docs/reference/i18n.md) and the Austrian glossary;
  keep CLI/daemon output machine-deterministic.
- [ ] Have the exit-tax preview name the Alt/Neu boundary (behind an opt-in
  argument, as goldens pin its shape) so the desktop's lot links to
  Transactions stop repeating the 2021-03-01 cutoff the tax engine owns
  (`lot_link` in `reports/ledger/exit_tax.rs`).
- [ ] Add a book-set treasury CSV/PDF export with BTC holdings/activity,
  per-book fiat rows, and a readiness manifest. Keep tax lots, transfers,
  capital gains, and mixed-fiat semantics book-scoped.
- [x] Add destructive single-book deletion UX and a scoped `ui.profiles.delete`
  contract. Resetting book data and deleting a workspace are separate actions.
- [ ] Remove the attachment files when a whole books group is deleted
  (`ui.workspace.delete`), as deleting one book does.
- [ ] Add scoped handoff import, selected-books audit-package export, and an
  actionable restricted technical-wallet-evidence path. Single-book audit export
  already exists; do not widen default disclosure when adding these paths.
- [ ] Add optional chat-history retention by session count or age, enforced
  at append time and configurable from CLI and desktop Settings.
- [ ] Offer a reasoning effort for HTTP models whose listing says nothing
  about it, such as OpenAI's reasoning models: the desktop offers none for
  them today. Learn it from something other than a guess by name (a
  connection-test probe, say); a refused effort is already retried without it.
  Contract: [the AI reference](docs/reference/ai.md#reasoning-effort-over-http).
- [ ] Ask OpenAI-compatible endpoints for reasoning summaries again once
  Kassiber can tell which models and organizations allow them (a model listing
  field or a connection-test probe); the Responses request leaves `summary`
  out because an unverified organization's refusal failed the turn.
- [ ] Finish biometric reveal gates for descriptor/token recovery and desktop
  remember-me affordances on Windows/Linux. Existing desktop Touch ID and CLI
  remembered unlock remain convenience over SQLCipher, never a substitute.

## Journal reproducibility

Shipped: [the reproducibility check](docs/reference/replay-bundle.md#reproducibility-check)
on the CLI, daemon, desktop and assistant.

- [ ] Measure the check on a large book: it holds up to three in-memory
  copies of the database (pristine, recomputation, determinism re-run). Done
  when the peak memory and time are recorded in the reference and a
  large-book run stays within the desktop's budget.
- [ ] Decide whether time-dependent inputs (for example an expiring pair
  dismissal) should report as `stale` rather than a difference when the
  check runs long after processing.

## Replay bundles

Shipped: [encrypted, generated replay bundles](docs/reference/replay-bundle.md#replay-bundle)
on the CLI, daemon and desktop.

- [ ] Add a daemon kind and a desktop picker for `replay-bundle verify` if
  maintainers want it in the app; the CLI verify needs no book today.
- [ ] Measure export on a large book (two journal runs plus the stored
  outputs in memory). Done when the peak memory and time are recorded in the
  reference.
- [ ] Teach the projection schema the value when a real book's export is
  refused with `replay_bundle_unfaithful` or `replay_bundle_unsafe_stored`.
  Done when the frozen test books and the demo organization export.
- [ ] Keep the interpreted values the projection still withholds (Codex review
  on #793/#794): Liquid graph `role` and `raw_hex` (decode and project the
  public graph facts), Binance's `network = "BTC"` rail, the `rate:`/`value:`
  prefix of an accepted coarse price, `at_category_override = "none"`, and
  Austrian marker tokens in notes and descriptions. Books that need one are
  refused as `replay_bundle_unfaithful` today; done when each has a
  value-level projection test.
- [ ] Compare engine-derived digests exactly instead of masking them: the
  fidelity and stored checks mask every 40+ character hex run, so balance rows
  whose keys differ only by a gap-hold digest share one masked key and only
  one of them is compared. Map the book's observation digests to the
  projected ones and mask nothing.

## Daemon, contracts, and performance

- [ ] Support OpenCode 2 OAuth-backed private turns once credentials can be
  refreshed safely without persisting the session or invalidating the original
  login. Key-backed private turns and ordinary sessions use the 2.x API now.
- [ ] Replace OpenCode 2's tool-catalog settlement delay with an explicit
  readiness barrier when its API provides one; the awaited MCP handshake and
  listing do not await its separate debounced tool-registry reload.
- [ ] Enforce AI consent, advertisement, and scope in one daemon-owned
  `authorize_and_execute` path shared by chat and MCP. MCP now runs within the
  user's External agents grant (per-call checks against the broker registry,
  the Assistant's plan-bound executors, the host's tool approval as consent;
  see [MCP](docs/reference/mcp.md)), but direct executor callers still fail
  open when the runtime state is empty, and fresh human review for
  `review.apply` is enforced only by the CLI client. Network, destructive, and
  idempotent metadata lives in `crates/mcp/src/tools.rs` (`MUTATING_TOOL_HINTS`,
  `EGRESS_WITHOUT_FLAG`) instead of the catalog (`crates/ai/src/catalog.rs`), where four mutating tools
  that egress still carry `egresses=False`; move it onto `ToolEntry`, pinned
  to the egress table, and have chat and MCP share it.
- [ ] Give brokered operations a full agent lifecycle: caller-supplied
  operation ids (reusing the broker's dedupe), `operator operations list`,
  `--no-wait` plus `operator operation result`, precise failed-vs-unknown for
  pre-transaction errors, and specific startup diagnostics instead of
  retryable `operator_broker_start_failed` (for example missing logind).
- [ ] Make a repeat open of a current database write nothing. Each open
  still runs about 30 idempotent write statements (source-funds link and case
  normalization, AI provider display names, BIP-329 wallet ids, custody
  component legs, the wages sentinel `INSERT OR IGNORE`, and `DROP`/`CREATE
  TRIGGER`/`INDEX IF EXISTS` pairs), so a CLI or MCP read opened while the
  desktop or a broker child writes waits for the lock and can end in
  `database_busy`. Gate them on schema version or a completed-migration
  marker, with a test that a second open issues no writes.
- [ ] Extend `commands describe` to catalog v2: argument JSON schemas (types,
  booleans, defaults, mutually exclusive groups), explicit secret-argument and
  sensitive-output registries, emitted kinds, egress class, and pagination
  location, with drift tests. Unify list pagination on `data.page`.
- [ ] Echo the resolved book scope in envelopes and report silent context
  switches (`workspaces create`, `profiles create`), so unscoped agent
  commands cannot act on a book changed by another client.

- [ ] Design general mutation-safe cancellation and worker execution beyond
  specialized AI/sync jobs. Use one SQLite connection per worker and preserve
  book scope, durable writes, shutdown, and cancellation semantics.
- [ ] Extend progress/cancellation UI to remaining long-running live actions
  after their execution semantics are safe.
- [ ] Decompose remaining CLI handlers into domain APIs with explicit input and
  envelope boundaries; do not rebuild shared domain logic in handlers.
- [ ] Centralize safe-view projection so CLI, desktop, and AI consumers retain
  their deliberate audience differences under one redaction contract.
- [ ] Generate the daemon and desktop allowlists from a common contract while
  preserving separate authority scopes. Existing drift tests remain required.
- [ ] Derive JSON Schema contracts from the Rust daemon types,
  with schema drift failing CI. The earlier proposal (Pydantic v2 models) went
  with Python.
- [ ] Add systematic generated-artifact secret-leak scanning in CI beyond the
  existing log redaction tests.
- [ ] Add focused documentation drift checks for command, verification, and
  safe-output contracts across contributor docs, security guidance, in-product
  AI references, and the CLI skill. Avoid recreating manual catalogs.
- [ ] Parallelize background `run_due_jobs` with single-flight handling and
  worker-owned connections; foreground cross-wallet parallelism does not prove
  background safety or performance.
- [ ] Batch cached-rate lookup and pricing updates in
  `auto_price_transactions_from_rates_cache`; prove equivalent pricing and
  journal results across missing/stale-rate cases.
- [ ] Represent a live but rate-limited connection as `throttled`, with a
  `rate_limited_until` countdown in freshness/sync results.
- [ ] Derive `kassiber.__version__` from package metadata; keep the existing
  version-drift check until duplicated version authority is removed.
- [ ] Replace the remaining generic Latin-1 PDF renderer with Unicode-capable
  output or a structured `pdf_unrepresentable` error listing codepoints.
  Update `test_pdf_report_substitutes_non_latin1_glyphs`; silent `?` substitution
  is not an acceptable final state.
- [x] Let the assistant and MCP agents ask a Bitcoin backend (Core RPC,
  Esplora, Electrum) fixed network questions: `ui.backends.query`
  ([asking a backend](docs/reference/backends.md#asking-a-backend)).
- [x] `kassiber backends query QUESTION [--backend B] [--height N|--hash H]
  [--txid T]`: the same questions from the CLI.
- [x] Check a chain-synced wallet's coins against a Bitcoin backend and store
  the total as a `node` balance checkpoint: `wallets checkpoints check`,
  `ui.wallets.checkpoints.check`, `ui_wallets_checkpoints_check`
  ([checking against a backend](docs/reference/balance-checkpoints.md#checking-against-a-backend)).
- [x] Stuck transactions and spending cost for the assistant: the
  `fee_bump` question and `ui_wallets_spend_cost` (advice only).
- [x] Desktop: an **Ask this backend** card on a saved Bitcoin backend's
  settings page (tip, fees, mempool, Core sync progress).
- [ ] Teach the `wallets-backends` skill reference about `ui_backends_query`,
  `ui_wallets_checkpoints_check` and `ui_wallets_spend_cost`.
- [x] Live updates: one switch per wallet that syncs it as soon as the user's
  own Electrum server reports a change
  ([external requests](docs/reference/privacy-and-security.md#external-requests-complete-list)).
- [ ] Live updates for wallets with a second source (BTCPay), address lists and
  Liquid: their scripts or requests go beyond the one descriptor source the
  switch covers today.
- [ ] Opt-in network watches ("tell me when this transaction confirms", "when
  fees drop below N") need an owner decision first: they are background
  requests, so each needs its own narrowly scoped switch under the egress
  rules, and a scheduler the daemon does not have yet.
- [ ] A block-anchored year-end: check a wallet's balance at a past cutoff
  against a backend (Electrum/Esplora history up to the last block before the
  cutoff) and show the stored checks on the wealth statement and year
  handoff.

## Privacy and security follow-ups

- [ ] Key exposure ([key exposure](docs/reference/key-exposure.md)) follow-ups:
  an opt-in check of the other script types of a wallet's keys
  (Keyhole's cross-format scan), which needs consented lookups for addresses
  the wallet does not watch.
  Still open from the #927/#928 external review: a replaced transaction is
  recognized only when the book stores the confirmed spender of the same
  input or retracted the replaced one (otherwise its change still counts);
  when two stored unconfirmed transactions spend one output and a confirmed
  third one wins, only the first is marked replaced (`Spend::record` keeps one
  conflicting spender), so the second one's outputs still count;
  a bare P2PK key carried by an unwatched input's prevout does not join the
  key index yet (only keys an input's unlocking data revealed do);
  an inventory `spent_at` without a spender on a confirmed coin or in an
  inventory-only wallet, and a hashlock-only P2WSH spend, count as exposed
  (cautious by design until the owner decides otherwise);
  amounts stay in the accessibility value under the app-wide hide modes
  (`ui::sensitive`, an app-wide choice).

- [ ] Backend certificate trust ([self-signed certificates](docs/reference/backends.md#self-signed-certificates))
  follow-ups: let the notification for an untrusted or
  changed certificate open the trust dialog directly (its source condition
  does not name the backend, so it opens Connections), and offer it from the
  title-bar connection check. Carry managed pins in `.kassiber` backups and
  rebind their paths on restore, so a restored backend keeps its confirmed
  trust instead of failing closed until it is trusted again. Teach the
  `wallets-backends` skill reference the three certificate error codes (now
  in docs/reference/ai.md).
  Remove a pin trusted from the Add backend form that was never saved (and a
  deleted backend's pin) once no backend names it; both stay on disk today.
  Editing a saved backend's URL or proxy keeps its pinned certificate (the
  Add form drops a pin on any endpoint change); drop or re-review it there too.

- [ ] Harden against infostealers running as the user: `exports/` and
  `attachments/` sit outside SQLCipher, CLI remembered unlock on Linux is
  readable by any same-user process through the unlocked Secret Service, and
  terminal operator leases default to "until lock". Encrypt or clearly warn
  about the first two, surface the Linux risk in `secrets status`, and give
  terminal leases a bounded default.
- [ ] Decide whether MCP results pseudonymize addresses and txids by default
  (stable per-book aliases, with a switch for real ids), which also limits
  what reaches an agent's AI provider.
- [ ] Verify whether Claude Code's and Codex's agent sandboxes block the
  operator broker socket for the agent's own commands while the host-launched
  MCP server still reaches it, and document the recommended settings.
- [ ] End the AI broker's whole process tree on Windows (a Job Object, plus a
  cooperative shutdown message so it can clean up). `TerminateProcess` ends
  only the `kassiber --provider-broker` process there, so a cancelled or
  timed-out chat leaves the provider CLI running; the daemon-owned temp root
  is removed best-effort afterwards.
- [ ] Add more Agent Client Protocol agents to `crates/provider-broker/src/acp.rs`
  once each can start with every built-in tool removed and none of the user's
  MCP servers, hooks, memory, or settings loaded, verified against a live
  signed-in CLI. Gemini needs a non-root way to override user settings (and to
  stop `tools.discoveryCommand` and `GEMINI.md` memory); Cursor and Grok need
  a tool-free ACP mode. See [the AI reference](docs/reference/ai.md#agent-client-protocol-agents).

- [ ] Finish the desktop restore contract for CLI `backup import --install`:
  it already refuses a live desktop or broker owner, but it still skips
  credential invalidation and proof that the restored inner DB is encrypted
  with a known passphrase, so a partition archive can silently turn a project
  plaintext.
- [ ] Keep encryption sticky: record that a project must be encrypted and
  return `resume_required` or `missing_database` instead of creating a new
  plaintext DB when the file is missing (interrupted `secrets init`, unmounted
  volume). An agent's `status` currently answers "run `kassiber init`".
- [ ] Extend the desktop's migration-copy warning to cover legacy locations.
  Surface and clean up plaintext leftovers: `kassiber.pre-encryption.sqlite3.bak`
  and `backends.env.pre-credentials-migration-*.bak` in `secrets status`,
  and startup warnings, with a cleanup command after
  `secrets verify`. Stage backup/restore/export temp trees inside the project,
  and create project dirs 0700 and DB/attachment/export/transcript files 0600
  regardless of umask.
- [ ] Stop `secrets status` from connecting to the Linux Secret Service when
  CLI remembered unlock was never enabled.

- [ ] Remove deprecated argv credential forms and migrate backend/wallet test
  setup to stdin/fd. Tighten plaintext dotenv-secret warnings into refusal
  after supported tests/examples no longer depend on secret seeding there.
- [ ] Separate descriptors and other sensitive wallet configuration from the
  generic `wallets.config_json` blob into typed project-local storage, preserving
  SQLCipher and compatibility boundaries.
- [ ] Complete explicit, opt-in guided Tor setup under
  [issue #311](https://github.com/bitcoinaustria/kassiber/issues/311). No silent
  install/start, global routing, or clearnet fallback for onion endpoints.

## Distribution

- [x] Replace the PyInstaller sidecar in release artifacts: the prerelease
  workflow ships the Rust binary as CLI and sidecar (plan 21 R7,
  [Rust packaging](docs/reference/rust-packaging.md)). The installed-app CLI
  path is unchanged.
- [ ] Run the R7 packaging natively: the macOS arm64 app and release signing
  (strip/re-sign, sidecar identifier `kassiber-cli-aarch64-apple-darwin`, Touch
  ID and Keychain continuity with a Developer ID signed Rust sidecar), the
  Windows build script and installers, and the first CI run of the Linux legs
  on Ubuntu 22.04 (glibc floor, CLI/desktop deb and rpm, AppImage). Local Linux
  evidence so far is functional only (host glibc 2.44, no dpkg/rpm/linuxdeploy).
- [ ] Extend reproducible builds beyond the Linux binaries. The Linux CLI and
  desktop binaries build in the pinned container and `scripts/reproduce.sh`
  compares the standalone CLI, desktop UI and bundled CLI with the downloads
  ([reproducibility](docs/reference/rust-packaging.md#reproducibility)).
  Record the result of a voluntary rebuild of the first published alpha using
  this workflow. Still open: deterministic desktop deb, rpm and AppImage (sorted
  entries, `SOURCE_DATE_EPOCH` mtimes) and a `BUILD_INFO.json` without the CI
  run id; Windows from the same container with `x86_64-pc-windows-gnu`
  (a test build worked once `crates/secrets` links `kernel32` in lower case;
  needs a start test on real Windows and a non-WiX or Windows-runner MSI
  step); macOS as an unsigned `.app` rebuilt twice and compared.
- [ ] Complete Linux channel provisioning and first-release checks in the
  [operator backlog](docs/reference/linux-packaging-operator-todo.md). Verify
  live candidates/signatures before publishing package-manager install claims.
- [ ] Lower the Linux CLI glibc floor before promising older RHEL/openSUSE
  support. Preserve the supported matrix in [Linux packaging](docs/reference/linux-packaging.md).
- [ ] Add Linux ARM64 packaging only when the Rust binary is built and verified
  on native ARM CI across CLI, Debian, AppImage, and channel metadata.
- [ ] Complete production signing/distribution activation: live macOS credential
  validation and clean-Mac signed/notarized installation, Windows signing,
  and Linux repository/artifact signatures.
- [ ] Publish the SSH release-key fingerprints
  `SHA256:UzYeHzOEIbanmYDAylIaGhI6dGFvhNOkszPXwUgzo9M` and
  `SHA256:ZsFuh9NJvT4wFU8QI2rRi05MspaPE404dJvgqQEyxjg` (`hasch`)
  on the Kassiber website and through one independent Bitcoin Austria channel and
  compare them with this repository (the owner approved embedding the first key
  in builds on 2026-12-07, for signed update notices and `verify-download`). Add two-person
  finalization once a second operator exists, and consider moving the key to
  an `ed25519-sk` hardware key; see [release signing](docs/reference/release-signing.md).
  Keep it separate from the CI-held Linux archive key. Update notices are
  believed only with the manifest block this key signed in the release notes.

## Deferred product decisions

- [x] Make "Reset book data" keep authored decisions (owner decision D1):
  the reset keeps decisions and documents, gives re-observed transactions
  their old ids back, re-binds or holds (`book_reset_decision_held`), and
  "wipe everything" stays a separate action. See
  [book reset](docs/reference/book-reset.md).
- [ ] Let the user discard one held reset decision instead of syncing the
  missing wallet or wiping the whole book (CLI, daemon, desktop review).
- [ ] Carry kept reset records into a network split
  (`book_network_migration`), or refuse the split while any are kept.

- [ ] Evaluate full-chain observation capacity and coverage before claiming it.
  Incremental local indexing and explicit evidence watches already exist; the
  remaining work needs bounded acquisition/storage/scale proof.
- [ ] Revisit optional server/REST operation only through an explicit future
  design. It is outside the accepted desktop/local CLI scope.

## Demo book

The bundled demo shipped as `kassiber projects demo` and desktop **Try the
demo** ([demo book](docs/reference/demo.md)).

- [ ] Regenerate `crates/kassiber/assets/demo-book.sql.gz` from a harness book
      whose wallets were synced until `transaction_graph_cache` holds the
      outside prevouts, so the graphs show every input amount offline
      (`scripts/build-demo-payload.sh`, steps in the reference).
- [ ] Live regtest demo with Docker (owner idea, deferred): on an explicit
      press, detect `docker` on `PATH` and a running engine, start a shipped
      compose file (bitcoind, electrs or esplora, elementsd; pinned images,
      ports bound to loopback only), replay the demo scenario onto that chain
      (the payload's transactions exist only on the generator's chain), add
      the loopback backends to the demo copy and sync. The harness driver
      (`dev/regtest/backend_stack.py`, `tests/integration/regtest_demo.py`) is
      Python and stays dev-only; the product needs a Rust supervisor for
      `docker compose up/down`, a stop on **Leave demo**, and a no-egress
      regression for launch and display paths.
- [ ] `kassiber projects demo` leaves an older copy that is still open on
      Windows for the next start to remove; add a startup sweep if copies
      pile up.

## Update checks follow-ups

- [x] Suggest a desktop package, download and verify on request, show progress
  in the sidebar and require a separate click to open the installer.
- [x] Show changes before download only when the notes already returned by
  the update check match the digest in the signed release manifest.

- [ ] Show the last update-check result (the CLI cache) at desktop launch,
  without a request, so the sidebar pill appears before the first check. The
  cache's `latest_version` alone is not enough: store and read the signature
  status too, or an unsigned newer release would be announced.
- [ ] Show a bundled "What's new" sheet once after an update (release notes
  shipped with the app, no request), as Cake Wallet does.
- [ ] Before the first stable release: a Stable or Preview setting for update
  checks (alpha and rc count as Preview), stable builds that refuse a prerelease
  even if GitHub labels it Latest, and a separate Homebrew cask and formula for
  previews. Going back to Stable must wait for a higher stable version, because
  an older app may not open a migrated book.
- [ ] Loopback release-server test for a successful `update` check that
  exercises the signed release-notes block end to end.
