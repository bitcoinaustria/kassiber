# Daemon Reference

Kassiber's desktop app talks to the Rust backend through a local JSONL
daemon (`kassiber daemon`, from `crates/daemon` in the `kassiber` binary). The
daemon is started by the desktop's supervisor
(`crates/kassiber-desktop/src/daemon.rs`), reads one JSON object per line from
stdin, and writes one JSON envelope per line to stdout.

Start it directly for development:

```bash
target/debug/kassiber --data-root /tmp/kassiber-demo/data daemon
```

The daemon bootstraps the normal Kassiber runtime: it creates the state
layout if needed, opens the SQLite database, and serves status from that
local store.

The desktop's supervisor starts the same command with the Rust `kassiber`
binary. `--kassiber-bin` or `KASSIBER_BIN=/path/to/kassiber` overrides it for
daemon startup during debugging. Otherwise packaged desktop builds start the
bundled sidecar ([Rust packaging](rust-packaging.md)). Development builds of
the app (with its `tooling` feature) then fall back to the checkout's
`target/release/kassiber`, then `target/debug/kassiber`;
`KASSIBER_REPO_ROOT=/path/to/checkout` points them at a different checkout.
Shipped builds never run a checkout binary. With none of these the supervisor
refuses with `daemon_binary_missing`.

The first record is `daemon.ready`. Its `data` includes `version` and
`supported_kinds`; read that payload for the running daemon's capability list.
The declaration is [`supported_kinds()` in crates/daemon](../../crates/daemon/src/lib.rs).
Renderer authority is a separate subset under the [desktop invoke contract](#desktop-invoke-contract).


For DE, US, CH, IE, GB, ES and JP, the book-wide `ui.reports.capital_gains`
read includes `countryFigures` for the selected year. The country layer
supplies decimal strings in the book currency and form metadata. A missing
amount is null. The status is `ok`, `empty`, `stale` or `unavailable`. Only
`ok` carries amounts. UK figures also carry `provisional: true` within the
30-day matching window. The journal and report readiness checks still apply.

`ui.reports.export_summary_pdf` writes a managed stakeholder summary PDF. It
accepts either an integer tax `year` (2009–2100), which the core resolves to
the book's own tax year ([tax years](tax.md#tax-years)), or optional
`start` / `end` RFC3339 timestamps, not both; optional `wallets` as an
array of wallet ids or labels; and `include_snapshot` to prepend an as-of-now
cover snapshot. Both desktops send the Reports page's `year`. With a `year`,
`timeframe` adds `tax_year`, `first_day` and `last_day` (the local days the
PDF shows); `start` and `end` stay the UTC instants it read. The export response includes `data_integrity` (now with an
`internal_transfers` count + volume), period-end `wallet_holdings` /
`holdings_totals`, current `snapshot_wallets` / `snapshot_totals` when
requested, and `balance_history` so callers can reconcile the generated PDF
against the portfolio-summary and balance-history report surfaces. The
response also surfaces `metrics` (including `unrealized_pnl`, `end_cost_basis`,
and BTC stack start/end), a `benchmark` block with BTC spot performance over
the period, plus `top_movements`, `top_disposals`, and `holding_age` so
callers can re-render the same narrative outside the PDF. The export is
portfolio-shaped and deliberately omits tax tables; Austrian tax PDFs remain
the authoritative tax handoff.

`ui.reports.export_austrian_e1kv_pdf` and its print preview take
`include_snapshot` too. It adds today's holdings to the PDF, which otherwise
covers the tax year alone; `sections` then lists `bestandsuebersicht`.

In `ui.reports.balance_history` and `reports balance-history`, a holding of an
asset other than Bitcoin has `market_value: null` until the book has a price
for it in its own currency. The summary report then leaves that period's total
value and the unrealized gain unknown. Its Bitcoin quantity and holding age
count BTC and L-BTC only; every asset's own quantity is in `asset_quantities`.
Full and summary reports leave out a balance chart with unknown values, keep
the table, and fill the msat column for Bitcoin only.

`ui.reports.export_year_handoff` writes the bookkeeping year handoff workbook
(`kassiber reports export-year-handoff`) into the managed exports directory. It
accepts an integer `year`, plus optional `draft` (explicit watermarked draft
bypassing readiness blockers without registering a saved report snapshot) and
`privacy_mode` (anonymises wallet labels to custody classes, omits transaction
IDs and raw wallet inventory), and returns `reconciled` plus `warnings`, so the
caller can show a reconciliation difference or a fallback year-end rate next to
the saved file. Like the other final exports, it fails closed on stale journals,
source freshness failures, and quarantines dated in or before the year unless
`draft: true` is passed.

`ui.reports.wealth_preview` (read) and `ui.reports.export_wealth_{pdf,xlsx,csv}`
(export) compute and render a point-in-time wealth statement (`Stichtag`
`as_of`, defaulting to today in the book's calendar). They accept optional
`as_of` (`YYYY-MM-DD` or RFC3339 with offset), `wallets` (list of wallet ids or
labels), `include_regime` (Alt-/Neubestand split), `include_valuation`
(cost basis, spot rate, market value, lower of cost or market),
`include_wallets` (per-wallet holdings table), `privacy_mode` (replaces
wallet labels with custody categories and strips transaction IDs), and `draft`
(explicitly marked draft with diagonal PDF watermark; no `report_snapshots`
record). `draft` and `privacy_mode` are also accepted by the other report
export kinds (`export_pdf`, `export_xlsx`, `export_csv`, `export_summary_pdf`,
`export_austrian_e1kv_*`, `export_exit_tax_*`, `export_year_handoff`).
Rendered wealth statements show provisional figures when selected
sources fall short of the cutoff. The read model's `isDraft` still reports
draft admission separately.
For `ui.reports.export_exit_tax_pdf`, a managed filename includes `-draft`
when the estimate has missing market prices or quarantined rows. This
reflects the PDF watermark. Only an explicit draft request allows draft
admission.

`ui.journals.verify` (read) runs the [reproducibility check](replay-bundle.md) on
the open book; it accepts only `limit` (1-200, default 20) and returns the
check's report. An identical recomputation includes the per-wallet `inventory`
comparison, including exact signed adjustments per asset. It does not contact
the network.

`ui.diagnostics.replay_bundle.export` (operator) needs `confirm: true` and
`passphrase` (at least 8 characters), refuses `file`, `workspace` and
`profile`, writes a managed `exports/diagnostics/replay-<time>.kassiber-replay`
and returns `file`, `bytes`, `sha256`, `encrypted`, `disclosure` and the bundle
`manifest`. It does not contact the network either.

`ui.transactions.export_platform_csv` writes the transactions in another
tool's import format into the managed exports directory. It accepts `platform`
(`cointracking` or `blockpit`) and an optional `wallets` list (or the single
`wallet`), returns `platform`,
`rows` and `warnings`, and fails with `transaction_export_quarantined` (details
list the blocking rows) when a quarantined transaction is in scope.

`ui.transactions.export_csv`, `ui.transactions.export_xlsx` and
`ui.metadata.bip329.export` also accept a `wallets` list. An empty list is
rejected rather than read as every wallet.

`ui.transactions.export_csv` and `ui.transactions.export_xlsx` (and their
preview) are lists of observed transactions, not reports: while an incomplete
custody component, unresolved custody quantity or stale journals hold back
reports, they still write the file with cost basis and gain/loss empty
(transfer links too when the journals are stale), a draft sheet title and
a `warnings` entry naming each reason. Any other gate failure still stops them.

The transaction exports (`ui.transactions.export_csv`, `export_xlsx`,
`export_platform_csv`) and `ui.exports.preview` also take a period: `range`
(`today`, `yesterday`, `this_week`, `last_week`, `this_month`, `last_month`,
`this_quarter`, `last_quarter`, `this_year`, `last_year`, `all`) or
`from`/`to` (inclusive `YYYY-MM-DD` days), plus an optional IANA `timezone`;
a preset together with days, or an empty field, is rejected. The desktop exports the days its
preview resolved, so a dialog left open past midnight writes what it showed.
The core resolves the bounds in the book's calendar by default and returns
them as `range` (`preset`, `timezone`, `start`, `end`, `first_day`,
`last_day`, `label`); the label also names the file. A quarantine outside the
period does not block a platform export; an undated one (no known time) still
does, and undated transactions left out of a period are counted in `warnings`.
`ui.transactions.dashboard` reports
the calendar as `history.accountingTimezone` next to
`history.accountingYears` (undated transactions are not a year).
`history.years` lists the years holding activity, newest first, each with its
`count` and inclusive `since`/`until` bounds, which the page's year choice
scopes to. They are counted in the request's display `timezone`, like
`buckets`, so a yearly bar and the year it opens hold the same transactions;
exports keep the book's calendar. `bucketSize` names how `buckets` are grouped
(`day`, `week`, `month`, `quarter`, or `year`); `all` over a decade or more
groups by year.

`ui.reports.cross_check` compares a CoinTracking or Blockpit CSV with the
book (`kassiber reports cross-check`). The renderer sends `tool`, `filename`
and `source_bytes_base64` from the native picker, never a path; the daemon
writes the bytes to a private temporary directory that is removed after the
read. Optional `wallets`/`wallet`, integer `year`, `tool_sources` (a list) and
`include_tool_wallets` narrow it; `include_other_assets: true` also compares
[other crypto assets](imports.md#other-crypto-assets-in-the-comparison). It is a read: stale journals and
quarantines do not block it, and nothing is stored or sent anywhere.
`ui.reports.export_cross_check` takes the same arguments and writes the
comparison workbook into the managed exports directory.

`ui.exports.preview` returns what an export would write without writing it:
`file_name`, `row_count`, `sheets` (each with `columns`, its rows as display
strings, up to 5,000 per sheet, and `total`), `warnings`, and `reconciled` for the year
handoff. It accepts `export` (`transactions`, `year_handoff`, `labels`) plus
`format`, `wallets` (or `wallet`), or `year`, calls the same builder as the export, and raises
the export's own errors, including the quarantine blocks. It is a local read
that never writes or fetches; BIP 329 key material is shortened.

`ui.wallets.list` gives each wallet a `completeness_class` and `scan_bounds`
(first/last observed transaction, last sync, declared scan start, warnings
such as `incomplete_by_construction`, `never_synced` and
`history_starts_after_first_funding`), shared with the CLI `wallets list`; see
[wallet completeness](imports.md#wallet-completeness-and-scan-bounds).

The assistant's attachment import uses AI-only kinds that are not in
`supported_kinds` and cannot be invoked by the renderer:
`ui.wallets.import_attachment.plan` / `.apply`, `ui.imports.rollback.plan`,
`ui.attachments.add_from_chat` and `ui.wallets.request_input`. Each names a
chat file by its id (`file-1` …) or via a prepared plan, never a path. Its `ui.imports.list` and `ui.imports.rollback`
calls go through the AI executor with a separate consent digest. Desktop
rollback uses `dry_run: true`, then `confirm: "DELETE"` and the returned
`plan_digest`. Both paths recheck deletions, custody links, checkpoint
evidence links and file ranges before writing. The assistant cannot detach
custody or checkpoint links. See
[onboarding with the assistant](imports.md#onboarding-an-unsupported-exchange-with-the-assistant).

`supported_kinds` describes daemon capabilities, not renderer authority. The
desktop forwards only its explicit subset; see the [desktop invoke contract](#desktop-invoke-contract).
Reveal kinds require their own local-auth flow and must not be added to the
desktop's ordinary invoke allowlist.

Chat capability selection, `tool_profile` defaults (`full` when omitted), and
execution validation are defined in [AI tool use](ai.md#tool-use).

The daemon binds [disclosure](ai.md#sharing-in-desktop-chat) to the resolved
provider and `permission_mode`. In Auto an unrestricted provider may receive
selected financial fields from the current book without a prompt, even
on remote and CLI routes. Explicit `sharing=private` disables this access.
Neither omission nor `sharing=full` can widen the mode or provider policy.
Auto alone accepts `sharing=book`. The desktop uses it to keep ordinary
page context, media, native sessions and richer results private even if
the provider appears local but the selected model forwards requests.
The desktop sets `expected_provider.model_remote=true` when a cached
listing identifies a remote route on a local provider. This hint can
only narrow access. Neither this hint nor `sharing=book` allows the
loopback exception in offline mode. The same classification drives the
answer's `privacy_receipt.remote_provider`.
File-only checks never gain automatic access to book figures.

For additional details the daemon can issue an `ai.chat.tool_consent_required`
named `ai.share_result` with its own call ID and the proposed provider
output in `arguments_preview.output`. Answer through `ai.tool_call.consent`.
This decision covers only the proposed output in this answer.
A preview with source `ui.transactions.batch`
contains a JSON object with a `results` array of two to eight compact
outputs requested together. Display all of them. One decision applies to
the entire array. Each approved result returns to its own call by position.
A denial withholds further transaction details for this answer, including
unsent results from that batch, rate coverage and report rows. It leaves
count-only reads available. An Auto search of private text on a minimized
route needs approval to share matches or totals. For search results
`arguments_preview.searches` identifies the requested field and redacted
search text locally, in output order with nulls for non-search items.
This context is separate from the exact output sent to the model. Reuse
requires the same query and identical output. Auto sets omitted `include_graph`,
`include_privacy` and `include_evidence` to false for transaction reviews
before the local read. Direct desktop review calls keep their own defaults.
Clients must review any history they supply.
`expected_provider` optionally pins the selected name, kind, base URL
and, when supplied, `agent_access`.
The daemon refuses a mismatch before sending the conversation. Native
cursors, unfinished work and session approvals are scoped to the book,
provider endpoint, model, permission mode, disclosure and provider access.

With tools enabled, `resume_work: true` requests the in-memory note of
advertised tool names and outcome codes when continuing a turn that ran out
of rounds. Minimized turns require this explicit flag. It never restores
approval or tool results. The chat ID and visible branch must also match.
The flag cannot be combined with either file check.

`inspect_files: true` requires tools and is mutually exclusive with
`analyze_tables`. For a bare PDF, image or mixed drop it enables only the
table analyzer and document reader as applicable. It forces minimized
sharing. Both checks use only new files, the latest message and no native
session. Approval and Auto separate document reader consent from sharing results.
In Full access the local reader can run and share projected rows and a
summary with an unrestricted provider without prompting. The original
stays local for this check. Review the recipient before including these
documents on a broader turn.

`analyze_tables: true` requires tools and limits this turn to the local
table analyzer. Only newly attached tables are checked. The first provider
request includes a minimized analysis in every mode. It omits filenames
and sample cells. The fields `rows_mapped` and `row_errors`
cover the data rows checked, independent of the sample size.
The check can include `row_issues` with source row
numbers and fixed issue codes, and `issues_truncated`. When issues exist,
`rows_parsed_without_fee_question` and `rows_needing_fee_answer` count
parsed rows across the entire table before truncation. When the columns are
unclear, `column_review_available` can indicate that another analyzer call
can ask to share a preview containing only `ok` and `columns`.
Automatic checks never send those labels. Full access can send filtered
labels on a model request. Approval and Auto ask first. A declined preview
also covers further detailed file inspection for this answer.
`unused_column_numbers` identifies omitted columns by one-based position
for an explicit map in the analyzer and in a ready plan. A successful
attachment import returns `wallet_transaction_count` from the write
transaction. See [desktop sharing](ai.md#sharing-in-desktop-chat).

The answer's `privacy_receipt.report_summary_shared` is true when the
worker completed a follow-up provider round with a compact readiness,
price-count or quarantine result. A local lookup at the round limit alone
does not set it. Absence of the flag says nothing about other disclosures
or a request that failed in transit.

In chat, `ui_imports_rollback_plan` accepts `batch="latest"` for a read-only
preview of the newest run across the active book. The daemon looks up the
newest run and reviews its exact ID in that book. With no imports the
summary reports `found=false`. The shortcut returns counts and flags to the
model in every mode. A write requires a specific ID and a fresh plan.

In minimized chat, `ui_imports_list` with `limit=1` returns `found` and,
when present, `preview_with.batch`. Only `ui_imports_rollback_plan` in
that answer can resolve the reference. The preview returns counts and
flags without a digest. The rollback writer rejects preview references.

For generic ledger attachments the provider-facing apply schema in chat
accepts only `{"plan_ref":"…"}` from the ready plan's `apply_with`. The
worker looks up the original arguments once in a later round of this
answer, before preview, consent and validation. Direct tool execution
continues to require the original plan digest, file hash, input version
and request. A reference does not grant consent.

In Approval and Auto, when a call requires a fresh decision, the daemon marks
the initial `ai.chat.tool_call` and the matching
`ai.chat.tool_consent_required` with `requires_confirmation: true`.
The tool name stays the same. Wait for the consent preview and require
an interactive decision, even for an otherwise reversible call. This
includes ranked edits without an eligible Auto reference, [imports requiring review](ai.md#permission-modes),
verified workbooks, proofs, confirmations, audit packages and source-of-funds
exports. Report exports never create a session grant. In the AI full XLSX
writer an omitted `verify` means false. Explicit verification covers every
wallet and cannot be combined with privacy mode.
Terminal chat declines these scripted requests even with `--yes`.

Chat permissions come from the mode, provider access and any explicit
sharing restriction. User text does not change those settings or remove
history. The model selects a view. In chat, `ui_report_blockers` and
`ui_journals_quarantine_groups` default to `view=summary` for flags, counts
and known current reasons. `ui_report_blockers` also accepts
`view=price_count` to return only the unpriced count and the current
missing-price reason and count when available. `view=details` requests
the ordinary result under the active disclosure policy. The daemon
consumes the view selector before dispatch. Direct calls and MCP keep
their existing schemas. A user refusal is `sharing_declined`. A disclosure
blocked by policy is `sharing_restricted`.

In a Private turn an approved compact result
can be reused verbatim within that answer. Approval does not carry to a
different answer, recipient or output. A ranked transaction metadata edit
requires a separate decision in Approval. Auto also asks unless the
edit is a reversible note or tag change bound to a local selection. Its preview
includes the locally selected observation. The model cannot supply a
ranking guard through the tool schema. For a singular ranking, chat can
return `tied_choices` and `more_tied` alongside the requested result.
Up to three matching choices come from the same observation snapshot.

For built-in Kassiber prompts in Auto, `ui_transactions_list` and
`ui_transactions_search` with `view=summary`, and `ui_transactions_extremes`,
support `display_locally`. It defaults off for ordinary Auto book analysis
and on for restricted providers or explicit private sharing. Set it to
true to keep the figures local. The daemon consumes
the flag before dispatch. The terminal `provenance.local_results` array
holds at most twelve display cards, each with filter context and
`groups`, `largest` or `smallest` rows. Keep this out of messages. An
oversized display fails without disclosing its figures. The model sees
counts, display status and tie flags. A singular, unique ranking can
return an `edit_reference` for the metadata tool's `transaction` field.
The worker resolves the exact selection once in this answer. The
executor checks it again under the write lock. Raw system prompts and
direct tool calls keep their existing contracts.

A terminal local calculation can also supply a `chart` in
`provenance.local_results[]`. It carries `kind` (`line` or `bar`), a
plain-text `title`, the shared `unit` and an inert `table` with tab-separated
cells and newline-separated rows. The first row names the columns.
Each data row has one category followed by one to four decimal strings.
An empty numeric cell marks a gap. The desktop validates the snapshot
again on replay. Chart output grants no additional reads or file access.

`ai.chat` accepts `permission_mode` (`approval|auto|full_access`, `approval`
when omitted). Full access authorizes each available tool directly. It
emits `approval: "full_access"` on consented calls without emitting a
consent request. Approval never bypasses scope, validation or the provider's
agent access. In Full access, explicit `sharing=private` or a restricted
provider keeps details beyond automatic summaries local without a prompt. Otherwise
a totals-only request in Full access may return the minimized aggregate
projection directly. A cross-book grant still expires with this answer
and prevents reusing its native session.

For a [local analysis document](ai.md#working-with-tables-and-cached-prices),
Approval and restricted Auto emit one `ai.chat.tool_consent_required` named
`ai.save_analysis`, with `format` and the data row count `rows` in
`arguments_preview`. Only `allow_once` permits that save. Full access and unrestricted Auto skip
the prompt. A matching `ai.chat.tool_result` completes the save call on
success, refusal, timeout, cancellation, outdated book data or publication
failure. The managed filename appears in
`provenance.local_results[].report_filename` after publication. This is
a local receipt and stays out of provider messages.

In Auto, `ui.maintenance.run` with omitted `sync`, `if_enabled` or
`never` can carry `approval: "auto"`. The ordinary maintenance executor
checks the report refresh policy. This decision gives no grant to
`sync=always`, direct wallet sync, or a later configuration change.

`ai.chat.permission_mode` takes
`{"target_request_id":"<active ai.chat request_id>","permission_mode":"auto"}`,
and stops the answer if the requested mode differs. It echoes the requested
`permission_mode` with `updated: false` and empty `released_call_ids`.
`cancelled: true` and `reason: "restart_required"` mean send a new turn.
Otherwise `reason` is `unchanged` or `not_found`. No waiting call is approved.
Stream records add `approval` to `ai.chat.tool_call` and `reversible`,
`egresses` and `can_allow_session` to `ai.chat.tool_consent_required`. See
[permission modes](ai.md#permission-modes).

If a later provider round fails after an encrypted write, the terminal
`error` record also carries local recovery data in `data.provenance`
(`restore_point` and `write_actions`) and `data.session_id` when saved.
The history entry has `finish_reason: "error"`. A branch can pass
`seed_session_id` with `seed_history: true` so the daemon can recover
references from the original chat's matching prefix in the same book.
The optional nonnegative `seed_count` limits the copied prefix to that many
messages before the current prompt. A saved error turn keeps its session's
tool diagnostics and any explicit chat-wide approvals in the running daemon.

For a chat without a saved `session_id`, clients may supply a random
`conversation_id` (1–64 characters) and keep it for that conversation only.
A new chat, branch or edit gets a fresh ID. The daemon uses this ID locally
to match tool-limit notes against the book and exact visible history.
Without either ID no note is reused. A saved session ID takes precedence.

The desktop sends `desktop_guidance: true` on `ai.chat`. This optional
boolean defaults to false. With the built-in Kassiber tool prompt it asks
the model to use tools or link to a supported screen and reserve terminal
instructions for explicit CLI questions. It grants no permissions and
includes no screen data. Custom prompts are unchanged.

`ai.chat` also accepts `read_pinned_entity` (boolean, `false` when omitted):
the desktop sets it when the turn's `screen_context` is an item pinned with
"Ask about this". With detailed access the daemon reads that item's local review packet
before the provider is called. See the
[pinned reads](ai.md#tool-use).

`ui.transfers.dismissals.delete` takes `dismissal_id`, or `tx_out` and `tx_in`,
removes that dismissal, invalidates journals and returns `deleted` plus the
removed `dismissal` (legs, reason, expiry). The desktop's Review screen calls it
to undo "Not a transfer". `ui.transfers.unpair` now also
returns the removed `pair`, and `ui.transfers.rules.delete` the removed `rule`,
so either can be recreated.

`ui.reports.privacy_hygiene` is a local-only, read-only privacy facts payload
shared by Settings -> Privacy, `kassiber reports privacy-hygiene`, and the
assistant read tool `ui_reports_privacy_hygiene`. It performs no network probe,
does not sync wallets, and does not refresh or mutate journals. Findings carry
`evidence_level` (`exact`, `derived`, or `unknown`) plus count-only evidence.
Unavailable counts remain `null`, retain an unknown limitation, and make their
enclosing fact's evidence level `unknown`. An unreadable active transaction
count also leaves journal freshness and processing need unknown rather than
claiming an empty book.
The payload is AI/export-safe by construction: it omits addresses, scripts,
descriptors, xpubs, backend URLs/tokens, wallet config JSON, raw importer JSON,
branch/index values, and derivation paths. The desktop Settings screen may
still show operator-facing endpoint rows through the existing first-party
backend-settings permission; that richer local UI view is separate from the
privacy-hygiene payload and is not what the AI tool receives.

`ui.reports.privacy_mirror` returns the public-observer findings, coverage
and conditional interpretations from the local Chain Analysis index. The
desktop can also receive `local_trails`, up to twelve observed Bitcoin paths
with physical references for navigation. The report uses wallet ownership
to select relevant examples without inferring ownership along a path.
`kassiber reports privacy-mirror` and the assistant tool
`ui_reports_privacy_mirror` omit these paths and use opaque references for
investigations. No report read contacts a backend or changes accounting.

`ui.reports.psbt_privacy` is a desktop/CLI local preflight path for raw
unsigned PSBT text; it is not in the assistant tool catalog, and raw PSBT
contents must not be exposed to AI. See
[`privacy-mirror.md`](privacy-mirror.md) for methodology, degraded states,
redaction, and non-goals.

`ui.reports.key_exposure` (read, Rust only and listed in
`kassiber_daemon::RUST_ONLY_KINDS`) checks the book's own Bitcoin addresses for
address reuse and public keys already on chain, from stored history and the
output inventory only; it accepts an optional `wallet` (id or label) and
`taproot_hidden` (boolean) and nothing else. Unlike the privacy reports it carries addresses, outpoints and
on-chain public keys for the owner; the assistant and MCP read only its
redacted counts through `ui_reports_key_exposure`. See
[key exposure](key-exposure.md#assistant-and-mcp).

During setup, `ui.backends.public_defaults` accepts
`include_migration_status: true` to include a `can_migrate_credentials`
boolean. It checks normalized field names in the already-loaded dotenv
configuration. Process overrides alone never enable migration. The flag
adds no credential names, paths or values and is omitted for ordinary reads.

The desktop manages [a single local Core session](backends.md#managed-bitcoin-core)
with six Rust-only machine operations. `ui.node.status` (read) takes no
fields. It reads cached progress and local installation and storage metadata
without probing. Before first start, `ui.node.location` (operator) accepts
only `folder`, an existing absolute local directory from the native picker or
null for the default. It previews the location in memory. A directory that
already holds a mainnet node's `blocks` and `chainstate` is used itself and
reported as `existing: true` with its `pruned` mode, read from its blocks each
time; any other becomes the parent of the fixed child folder. Only Start may create the child or the marker file
and save the binding (`configured: true`); it refuses an existing folder's
other mode.
`ui.node.start` (operator) requires `confirm: true`,
a boolean `download` authorizing installation if missing, and a boolean
`pruned`. A custom folder requires the exact `location_id` from the last
response. Boolean `tor_only` defaults to true.
Only explicit false permits direct download and peer traffic for this run.
With explicit `tor_only: true`, `tor_setup: "install"` permits fetching the
Tor Project bundle directly if missing. `"start"` permits only cached Tor.
Omitting `tor_setup` uses an existing local SOCKS5 service when Tor is enabled.
Optional booleans `background` and `autostart` default to false. The former
hands this launch to an independent invocation of the same packaged binary.
The latter requests login registration with managed Tor via Linux XDG
Autostart, a macOS LaunchAgent or Windows Startup Apps. The reported
`autostart` flag requires both the local opt-in and matching registration.
The OS may separately suppress a registered startup item.
Omission leaves any existing login preference unchanged. `ui.node.login`
(operator) accepts only a boolean `enabled`. Enabling separately requires
both packages and a saved storage choice. Disabling works without the drive.
Responses include `background`, `autostart` and `login_available`.
Managed Tor reports `tor_download`, `tor_verifying` and `tor_connecting`.
After 30 consecutive seconds at 5% it can switch once to `tor_bridge`.
The percentage then tracks the new Tor bootstrap attempt. This retry
only uses the cached, verified bundle and shares the original deadline.
If bootstrap exceeds three minutes, `tor_timeout` ends the attempt without
starting Core or switching to a direct connection.
The SOCKS5 check precedes the Core download or launch. A missing or
mismatched data folder yields `drive`. Rechecking never starts a job. An
existing folder can also yield `in_use` (another Core holds its lock; nothing
was written) or `wrong_chain` (it follows the other side of the
[2026 split](backends.md#the-2026-chain-split); Core was stopped).
For an eligible foreground archive, cached status includes `txindex`
(null, `absent`, `busy`, `restarting`, `building`, `ready` or `failed`),
`txindex_min_gb` and a `txindex_offer` only when available. Each offer
expires 15 seconds after issuance. Status updates never extend that deadline.
`ui.node.enable_txindex` (operator) accepts exactly `confirm: true` and
`token` from that offer. The owning worker rechecks the installation,
archive, storage, chain and RPC activity before restarting its own child.
A busy child stays up. A new offer requires a new confirmation. Acceptance
of the request does not establish that the index is built. Check status.
`ui.node.stop` (operator) takes no fields and requests cancellation
or shutdown for the current foreground or background session. Daemon
shutdown cancels only its own foreground worker. Responses contain stage, integer percent, installed flag,
storage mode, `tor_only` for the current or last job (true before any job),
available GB when known, `tor_installed`, data directory `data_dir`,
`location_id` (null for the default) and pinned version. The caller cannot
choose an executable, download source, RPC method or cookie path. The controls are
absent from AI and MCP. Saving a backend remains a separate book operation.
The managed credential reference `kassiber-core-v1` resolves only to the
local mainnet cookie and direct loopback endpoint. No proxy is accepted.

`ui.backends.query` (operator, Rust only and listed in
`kassiber_daemon::RUST_ONLY_KINDS`) asks one Bitcoin backend one fixed
network question. It accepts `question`, an optional `backend` name, and
`height`, `hash` or `txid` where the question takes one, and refuses every
other key. Each request is a user action that contacts that backend: offline
mode and `KASSIBER_NO_EGRESS` refuse it, and an unsupported question answers
`supported: false` without contacting anything. It is an assistant and MCP
tool, and the desktop sends it from the **Ask this backend** card of a saved
Bitcoin backend's settings page, one request per press. See
[asking a backend](backends.md#asking-a-backend).

`ui.wallets.checkpoints.check` (operator, Rust only) asks one Bitcoin backend
which of a chain-synced wallet's coins are unspent at its tip and stores the
total as a `node` balance checkpoint. It accepts `wallet`, an optional
`backend` and `expected_input_version`, holds no write lock while the backend
answers, and is refused offline and under `KASSIBER_NO_EGRESS`. See
[checking against a backend](balance-checkpoints.md#checking-against-a-backend).

### Transaction observations

`ui.transactions.list` and `ui.transactions.search` support three optional
views. Omit `view` for the desktop page with grouped movements and signed
display ordering. Use a single asset for meaningful amount comparisons.
Explicit views require a selected book. A count of zero means the selected
book has no matching observations.

| `view` | Result |
| --- | --- |
| `observations` | Individual rows. `sort=amount` uses exact principal before applying the limit. The row includes `principal` as a decimal string in asset units, integer `principalMsat` and `feeMsat`, `direction` and `occurredAt`. Treat a row with `timeUnknown` as undated. The response includes `inputVersion` and an amount rank can report `firstTied` even with a limit of one. |
| `count` | `total` over the complete filter, without returning rows. |
| `summary` | `total` plus up to 200 groups by asset and direction. An optional `group_by` of `wallet`, `year` or `month` adds a grouping dimension. Periods use UTC. Narrow the filter if there are too many groups. |

Summary groups include `count`, the number `excluded`, and exact decimal
`principal`, `fee` and `walletDelta` in the asset. By default all three
views include excluded observations and both legs of internal movements.
The `kind` filter checks the recorded kind. Use `flow=payments` to omit
internal transfers and swaps. This filter returns `journals_stale` until
the book has current classifications. Unfiltered observation reads remain
available. Observation totals alone establish neither
ownership nor taxable income. Keep `timeline` separate from these views.

With `query`, the optional `query_field` restricts matching to `description`,
`counterparty` or `note`. All whitespace-separated terms must appear in that
field, in any order, after Unicode lowercasing. The trimmed query must be
1–160 bytes. Percent and underscore are literal. The filter applies before
totals, ranking and pagination and is bound to the cursor. A page reports
it as `filters.queryField`. Omitting the field keeps the broad search
for direct reads. The chat schema for `ui_transactions_search` requires
`query_field`. The worker translates an explicit `any` to a broad read
before invoking the underlying tool.
In Private chat, the model sees a temporary reference for `nextCursor`
on transaction lists and searches. Kassiber expands it for a later call
to the same tool in that answer. Direct reads retain the usual cursor.

`ui.transactions.extremes` accepts `which` of `largest`, `smallest` or
`both` (default), a limit of 1–20 per end (default 3), and filters
`asset`, `direction`, `wallet`, `since`, `until`, `kind` and `flow`.
It ranks individual principals in one snapshot. Check `largestTied` or
`smallestTied` before selecting a specific observation.

### Filtered transaction timeline

On `ui.transactions.list`, `openCollateral: true` selects posting rows for
groups with outstanding or invalid collateral using the same reconciliation
as `open_locks`. It applies before counts and pagination and binds the cursor.

The optional `timeline` object on `ui.transactions.list` uses the list's
filters and chronological UTC periods. Omit it for ordinary list results.
Retained offsets are normalized before grouping and filtering a window.
Within each lane, full UTC instants (including microseconds) sort first,
then transaction ID breaks ties. The display minute is never the sort key.
List and timeline rows keep the original `occurredAt`. When present,
`timelineAt` supplies the normalized UTC instant for locally built timelines.

- Set `scale` to `year`, `month` (default) or `day`. The response includes
  a `snapshot`, empty `txs` and `buckets` with `slot`, `count`, `gaps` and
  `reviews`. Slots are active years, months, dates or `?` for undated rows.
  A reviewed pair counts once. Its representative prioritizes documented
  gaps, then review, then the most recent matching leg.
- Repeat the filters and scale, put the returned snapshot in
  `timeline.snapshot` and request up to 20 keys in `timeline.slots`.
  Each wallet-period cell in `cells` references one preview in `txs`.
  A movement can appear in both lanes. Use bucket totals for overall counts.
  The desktop can request `timeline.collateral: true` on these windows.
  Each cell then includes the filtered collateral transaction IDs in
  `collateral`, including payments beyond the preview. Only the principal
  lane lists them. The option binds the window cursor and adds no names.
- With one slot and its exact `timeline.wallet` lane label, `events` links
  chronological positions to `txs`. Use a zero-based `timeline.offset` to
  jump directly. `nextGap` and `nextReview` locate subsequent affected
  events in that lane and period.

Pass the top-level `questions: true` on a list or timeline request to have the
core mark unexplained payments: an included, unquarantined deposit or
withdrawal with no name, note, tag, tax or kind classification, loan mark,
commercial link or reviewed movement. Rows then carry `question: true`,
the overview the labels of all matching `wallets`, buckets a `questions` count, cells a `firstQuestion` position and events a
`nextQuestion`. Two such payments that fit only each other as a move between
own wallets (same asset, received between two hours before and 72 hours after
the send, at most 1% or 2,500 sats missing beside the recorded fee, not
declined) also carry a `match` with the whole move: `sent`, the `received`
list, `missingSat` (what was sent but neither arrived nor recorded as the
fee) and `late`. Each side has `id`, `account`, `occurredAt`, `amountSat` and
`feeSat`, inside the filter or not. Payments
without such a match can still have a late one: received up to 30 days after
the send with at most 1% and at most 2,500 sats missing, `late: true`. A send that no
single payment fits can have arrived in two or three parts: `received` lists
them when they add up to exactly what was sent (without its fee) within 72
hours, in one way only, and no other send could use one of them. A match counts once, where the payment left,
as `matches`, `firstMatch` and `nextMatch` instead of as questions. An exchange withdrawal
without any arrival, note, tag or classification carries `missing: true` as
well and is counted as `missing`, `firstMissing` and `nextMissing` instead,
whatever text the importer gave it. `timeline.detours` can name up to 500
payments that `timeline_paths` found to have come back; those of them that ask
and match the filters count as `missing` too, and still as questions. Repeat it
with the snapshot. A period's preview shows a history gap
first, then such a payment. A match
is a display hint and never changes the books. With this flag, links from the last journal run stay visible
while only transaction edits or declined matches wait for the next run. After an import, link
change or upgrade the response behaves as without them and marks no questions.

All modes honor the top-level `limit` (maximum 500). For further records
pass `nextCursor` as `cursor` on the same request, omitting `timeline.offset`.
Restart from the overview on `stale_timeline` after a change of journal
inputs, processing state, scale or filters.

### Transaction search and detail

The command palette calls `ui.transactions.list` with `match_all_terms: true`
and a nonempty `query` of up to 160 bytes. Each whitespace-separated term
must occur literally in a field or tag on the same transaction. Both the
query and the record use Unicode lowercase, preserving accents. The filter
applies before counting and paging and is bound to the cursor. Omitting the
flag preserves the usual single-pattern search.

`ui.transactions.resolve` is the narrow local lookup used by deep links and
global search: it accepts a Kassiber transaction id or external transaction id
scoped to the active profile and returns at most one safe transaction display
row. When several rows share the external id (a CoinJoin or batched deposit) it
shows the newest and lists the others, with full ids, in
`sharedExternalIdMatches`; a query that matches no row exactly may be a
qualified `<txid>:<wallet id or label>`, `<txid>:in|out`, or both, which
selects one row or fails with `ambiguous_reference`. It does not create a
browser-side search index. With `include_priced_amount: true` the row also
carries `pricedAmountSat`, the quantity a typed price applies to
([tax](tax.md#quarantines)). An outgoing BTC row also includes `paymentMsat`,
the exact payment excluding the network fee, as a decimal integer string.

`ui.transactions.graph` is the read-only transaction-detail graph model. It
returns one transaction's safe metadata, public input/output references, fee
metadata when locally known, graph support level, warnings, ownership/accounting
annotations, and reviewed paired-route context. Bitcoin transactions with
stored valued vin/vout can render a proportional flow graph; records with only
safe references render a reference/amountless graph; graphless imports return a
typed empty state. Liquid confidential transactions may expose public
references while keeping confidential amounts unsized or hidden.

A reference lookup only ever reaches infrastructure the user chose, and it does
not depend on how a wallet is observed. The wallet's own backend is tried first —
a BDK or LWK descriptor wallet points at its Esplora/Electrum server, a Core
wallet at its node, a Silent Payments wallet at its scanning server — then the
user's other backends whose kind can answer a transaction lookup. Wallets whose
backend cannot (BTCPay stores, exchange connections) fall through to those;
wallets with no backend at all keep a graphless payload carrying an explicit "add
a backend" action rather than a guessed graph. The servers Kassiber seeds so a
fresh install can sync are deliberately excluded: sending the txid of a
transaction to a third party is not something a convenience default should do
silently. A seeded default becomes eligible once the user points a wallet at it,
selects it as the default, marks it as their own infrastructure, or defines it in
the environment. That ordered list is the explicit lookup (`allowPublicLookup:
true`, the user's "Look up on-chain" press).

`lookup: "wallet_backend"` is the desktop's automatic lookup when it opens a
transaction (it conflicts with `allowPublicLookup: true`; `"none"` or absent is
a local read). It asks only the backend the transaction's own wallet syncs from,
and only for a Bitcoin on-chain wallet whose history an on-chain backend sync
observes and that has synced at least once; it never falls back to the book's
default or another configured backend, and has a 6-second budget. A wallet
without such a backend (BTCPay's wallet history, a file import, an exchange) is
looked up when the row names its Bitcoin transaction: the backends marked
`infrastructure_owner = self`, the book's default first, then explorers,
Electrum and Bitcoin Core; with none marked, the one server the user chose (the
default, else the only one they added) and no second. A shipped backend counts as
chosen once picked in setup or through `ui.backends.set_default`, which records it
(`settings.default_backend_chosen`); one nobody chose is never asked. Before any
request it refuses, answering the local graph with an info warning, when offline
mode or `KASSIBER_NO_EGRESS` is on (`wallet_backend_lookup_offline`), when the
"Load transaction details automatically" preference is off
(`wallet_backend_lookup_disabled`), when the
wallet never synced, is a Liquid wallet, or the row names no Bitcoin transaction
(`wallet_backend_lookup_unavailable`), or when there is no server to ask
(`wallet_backend_lookup_no_server`). Stored, local and cached
references answer first, as for the explicit lookup. The preference is a
machine-wide owner-only file, `<state root>/config/wallet-backend-lookup.json`
(`KASSIBER_WALLET_BACKEND_LOOKUP_FILE` overrides the path), holding
`{"enabled": bool, "schema_version": 1}`; a missing file means on and an
unreadable one off. The desktop writes it as it writes the update-check
preference; no daemon kind reads or sets it. The AI's graph tool accepts only
`transaction`, so neither lookup is reachable from the assistant, MCP or the
operator broker. See [privacy and security](privacy-and-security.md#external-requests-complete-list).

When the user allows a configured public backend lookup, the daemon caches only the sanitized
reference graph inside the local DB/SQLCipher boundary, keyed by schema version,
chain, network, and txid, so reopening the same transaction does not refetch the
same public tx/prevtx material. Previous outputs are resolved from that cache
first and from the configured backend otherwise, deduplicated per txid and capped
so a many-input transaction cannot fan out into an unbounded run of requests.
They are deliberately not read out of the profile's own stored transaction rows:
a stored row's output list is not guaranteed to be the transaction's complete,
in-order set, so its index cannot be trusted to identify the spent output. The
payload reports the row's resolved `chain` and `network` so clients do not have to
infer the network from asset labels. Kassiber deliberately does not persist raw
serialized transactions for this graph cache: the graph endpoint needs only the
normalized refs, prevout values/scripts, and size metadata required to rebuild a
complete current-transaction graph, not witnesses, arbitrary script payloads, or
backend response shape. The payload never returns descriptors, xpubs, backend
URLs/tokens, wallet config, raw files, raw JSON blobs, or other secret-bearing
material.

`ui.transactions.review_context` is the AI-oriented composite review packet.
It accepts one transaction id/txid plus bounded include flags and joins the
safe transaction row with the local graph, journal events, append-only edit
history, audit/evidence readiness, attachment labels, commercial provenance,
source-funds links, reviewed transfer/direct-payout state, loan marks/hints,
privacy findings, staleness, and deterministic next-action descriptors. It
never performs public lookup. Raw evidence URLs, managed paths,
document bytes, backend identities, descriptors, xpubs, and raw importer JSON
are removed before provider context. The kind is AI-only and intentionally
absent from the desktop invoke allowlist.

`ui.report.blockers` returns the core's `ready` verdict and the book's
`blockers`. By default this is a maintained read like
`ui.reports.capital_gains`. A book whose report-read refresh policy is on
may refresh first. Desktop Review uses `ui.report.blockers.snapshot` to read
stored state without maintenance. Older daemons reject this distinct request,
and Review then shows readiness as unavailable. The Reports page and AI tools
keep their existing refresh policies. The collateral blocker includes the
number of unresolved groups in `group_count` and the `transaction_id` of
the first group's invalid entry or latest unmatched return.
Strict report failures with code `loan_return_unresolved` include the first
such target in `details.transaction_id`.

`ui.transfers.dismissals.list` reads the profile's transfer-candidate
dismissals (`include_expired`, `limit` up to 500) with both legs' full ids,
wallet, direction, asset, amount and time, and `expires_at` (null: never). It
backs `transfers dismissals list`, the AI tool and the desktop Transfers
screen, which lists automatic pairings the owner undid (so they can be
restored after a reload) and is on the desktop invoke allowlist. It returns
the same class of data as `ui.transfers.list`. `ui.transfers.suggest` and
`ui.transfers.review_context` return profile-wide `exclusions` counts
(`excluded_by_active_pair`, `excluded_by_dismissal`,
`excluded_already_journaled`), so an empty candidate list is explained.

## Transfer pairs and exchange economics

`ui.transfers.list` is the desktop's pair list: the CLI's `transfers list`
rows. With `priced: true` (the Transfers screen) it adds each leg's
`fiat_value` and, for linking a transfer part by part,
each leg's `unlinked_msat` (its transaction's principal less what the active
pairs allocate from or to it) and each pair's `shares_legs` (true only for a
same-asset `manual`, `coinjoin` or `whirlpool` pair at carrying value, the
pairs whose transactions may take further pairs). Both are read-only
projections of the stored allocations and say nothing about tax or
ownership: an uncovered amount is not a disposal, a fee or income, and how
the journals treat it is read from the quarantine. Without `priced` the rows
keep the shape the assistant reads. [Assistant access](ai.md) describes
the projections available to agents. A further pair is
still planned and validated in full.

With `{"economics":true}`, `ui.transfers.list` returns the same local analysis
as `kassiber --machine transfers list --economics`. It cannot be combined with
`priced: true` or `include_unlinked: true`. The response data contains
`snapshot`, `input_version`, `currency`, `journal_current`, `events`, `routes`, `wallet_search`, `annual`, `total`,
`skipped` and `next_offset`. The skipped count covers unusable observations or links. Missing or stale journals leave the booked
figures unavailable. The comparison can still use the local observations.
`limit` (1–250, default 50) and `offset` (default 0) page through events.
Pass `next_offset` as `offset` until it is null. The CLI uses `--limit` and `--offset`.
Compare the opaque `snapshot` on every page, including the first annual
drilldown. It binds the active workspace and profile, `input_version`,
`wallet_search.graph_revision`, journal freshness, the last publication
(processed input version and exact timestamp) and the benchmark quotes used
across the full result. A corrected quote in a foreign currency can change
a comparison even when the journal stays current. Republishing the same
inputs can change routes and booked amounts. If the snapshot changes, discard the
page, restart at offset zero without a group, and reselect the annual group
from the new summary. An unavailable annual index returns a validation
error with `details.unknown_annual_group` set to true. Restart from the
summary in that case too. The snapshot is a result field only.

The desktop requests `group_routes: true` with `economics: true` for its
Matches list. The default, CLI and assistant views still page individual
events. In the grouped view, each complete possible sequence of 2–12 events
occupies one row at its newest event's position. `total`, `offset`, `limit`
and `next_offset` count those rows. Keep the same mode while paging.
For a route with `grouped: true`, the event in the list is its newest
member. Its prices and fees apply only to that member. The route's
`steps` contain the full public events with `next` links, including every
branch. Open and truncated paths keep their individual rows. Annual
statistics always use individual purchases and sales. An `annual_index`
filter restores individual rows even when grouping was requested.

A leg of a wallet that holds its bitcoin on Ark (Coinos Spending or a BTCPay
Bark wallet) carries `layer: "ark"`. It names the network to display. Its
`rail` stays `bitcoin`, and matching, routes and the event's `kind` use `rail`.

For purchases and sales, `execution_rate` divides consideration by principal,
while `effective_rate` uses the payment and wallet movement. A positive
`effective_premium_pct` means the buyer paid above market or the seller
received above market. A reported value without a known cash split may
leave either rate unavailable. When two different assets are compared,
`effective_rate` gives units received per unit sent. The premium compares
the legs' market values in the book currency at the outgoing time.

The comparison uses exact positive local quotes at or before the observation
within 24 hours. For trades and swap legs, `LBTC` and `L-BTC` use the
corresponding BTC quote in the comparison currency. Events and annual
groups retain the observed ticker. Other assets require their own quotes.
The comparison never assumes a stablecoin peg. `execution_delta` subtracts
the principal's market value from the trade consideration. For buys and
sales, `effective_delta` subtracts the wallet movement's market value from
the unsigned fiat payment. For conversions it is incoming market value
minus outgoing market value. Both fields use the displayed currency.
The differences may reflect timing or spread. Only independently supported
fees appear in `fees`. On complete same-unit links, `difference_msat` is the
remaining signed shortfall after known charges. A reviewed Liquid transfer
between `LBTC` and `L-BTC` keeps the full debit and lists observed and
owner-attested fees separately. Partial and shared links omit the full
transfer fee and residual.

Annual summaries cover purchases and sales across all pages. Each group
distinguishes the year, provider, side, asset and currency. The average of
the individual effective premiums excludes events without a
comparable price. To inspect one group, pass its zero-based position in
`annual` as `annual_index` (CLI `--annual-index`). Keep that filter when
continuing. The event page, total and next offset follow the filter.
The annual summaries remain complete.

**Possible sequences.** An event's zero-based `route_index` selects an entry
in this response's `routes`. The read constructs paths before filtering and
paging, so a step may come from another page or annual group. Use the
default ungrouped `events` for activity totals. Each route has `status: "possible"`, chronological
`steps`, and `branched` and `truncated` flags. A step's `next` lists the IDs
of its direct successors in this view. Follow those links when a path
branches. A branch can split into several payments or combine several credits.
The read shares complete paths across rows and limits longer paths to a
neighborhood of 12 events around the selected row. Inspect other events
for the rest. Route indices are local to one response.

For example, a EUR purchase of USDT may precede a USDT to BTC conversion
and a transfer to Lightning. Existing matched events supply each conversion
or wallet change. The read compares a credit with a strictly later debit
within 24 hours of that credit, including the observed outgoing fee once.
The wallet, asset and applicable Bitcoin rail and network must agree.
One-to-one matches require a unique equal amount in both directions. These
also populate `possible_previous` and `possible_next`. A split or merge
requires the entire opposite window of 2–11 movements to balance exactly.
Each child must see only that parent. An equally balanced alternative
blocks a direct match. The read never searches arbitrary subsets.

Other observed movements can rule out a match without becoming steps.
Shared or partial allocations, undated or reversed movements,
privacy boundaries, repeated payment hashes and known Bisq escrow legs
cannot bridge events. A step can have `open_before` or `open_after`, or a
standalone event can have `route_open`. Values are `competing` for competing
matches, `unordered` for ambiguous order and `unavailable` for an ineligible
counterpart. Missing evidence can also leave a path with no neighbor.

On a complete linear view with no open match, `effective_rate` divides a
known fiat payment by the crypto quantity at the opposite end. The object
includes `currency`, `asset`, decimal `amount` and `display_amount` rounded
to two places for rates of one or more. This comparison uses the observed
endpoints. It establishes no fee, ownership, lot allocation or taxable gain.
The read leaves review decisions, journals and report readiness unchanged.

**Possible missing wallets.** A `wallet_path` event links a known BTC
outflow to a later receipt through one to three locally observed spends.
Each spend must consume the exact previous output. There is no 24-hour
cutoff for these paths. A hop counts one spend, so three hops do not imply
three wallets. For example, a payment to a merchant followed by a refund
could also explain the same path.

The event has `status: "possible"`, the current custody `gap_id`, local
transaction IDs in `out` and `in`, `occurred_at`, `received_at`, `hops`
and an ordered list of `hops + 1` integer strings in `balances_msat`.
`difference_msat` is the first amount minus the last. It assigns no fees.
`competing` flags competing gap candidates. The event appears in the activity
count only. It cannot supply an economic route, annual group or journal entry.

`wallet_search` gives the whole search's `found`, `max_hops`, local graph
revision and `limited` flag. The [local search](local-chain-analysis.md#missing-wallets-in-matches)
uses existing gap candidates and existing observations. A limited search
may return no paths even when other economic activity is available.

For the desktop timeline, `ui.transfers.list` accepts `economics: true`
with `timeline_paths: true` and no paging, grouping or annual filter.
This read returns `input_version`, `limited` and a bounded `paths` array
with `out_id`, `in_id`, `hops`, `competing`, `gap_id`, `difference_msat` and
the times `out_at` and `in_at`. `asks` is `question` or `missing` while the
outgoing payment is unexplained (see `questions` below), otherwise null. It reuses the same
local search and skips price comparisons and journal projections. The
assistant continues to use the ordinary economics read.

`ui.chain_analysis.follow.plan` (`transaction`, optional `max_hops` 1 to 6,
default 3; Rust only, desktop allowlisted, capability `read`) prepares
following a sent Bitcoin payment forward. It is local and returns `plan_id`,
the `server` it would ask (`name`, `kind`, `host` without credentials, and
`wallet_syncs_here`) and the bounds as `effects`. `last` is what the latest
lookup that went at least as far found, with `looked_up_at`, or null. It is
worked out again from the stored observations and today's book, so a wallet
added since counts. The wallet's own sync server
is the only choice for a wallet that has one. `follow_unavailable` carries a
`reason`: `no_transaction_id`, `unclear_amount`, `no_server` or `network`.
`ui.chain_analysis.follow.start` (the same arguments and `plan_id`; capability
`operator`) checks that the plan is unchanged and returns the receipt of a
background job, which alone contacts that server. Read it with
`ui.chain_analysis.jobs.get` and stop it before its next request with
`ui.chain_analysis.jobs.cancel`. A stopped lookup stores nothing. Its receipt has
`local_only: false`. A `result` with `status: "refused"` has a `code` and
`reason` instead of findings: `follow_unavailable` with `unclear_output` when the transaction does not say
which output is the payment, and with `spender_index` for a Bitcoin Core
without `txospenderindex`; `follow_unreachable` when the server is silent.
Otherwise the result has a `status` of `returned`, `resting`, `moved_on` or `unknown`,
the lists `returned` (`id`, `account`, `occurredAt`, `amountSat`, `hops`,
`mixed`) and `resting` (`address`, `amountSat`, `hops`, `mixed`), the sums
`returned_sat`, `resting_sat` and `moved_on_sat`, and why a branch ended in
`stopped` (`hops`, `many_people`, `busy_address`, `unclear`, `budget`,
`unavailable`).
`addresses` lists every stop on a way that led back or to coins that still sit
there, for adding the missing wallet. `mixed` marks amounts that other coins joined, which are upper limits.
`fee_sat` is null in that case. `whole` is true only when one receipt is the
entire payment less the fees on the way. The transactions read are kept as
reference observations. Nothing is linked or booked.

`ui.transfers.pair_options` (`tx_out`, `tx_in`; Rust only,
desktop allowlisted, capability `read`) says which ways the book lets two
transactions be paired before anything is planned: `policies` lists
`carrying-value` and `taxable`, each with `allowed`, and for a refusal a
`reason` (`same_asset`, `cross_asset`, `network_mismatch`) and the `message`
`transfers pair` would give. It runs the asset, country and network checks of
pair authoring and writes nothing; whether a leg is free is still decided when
the pair is planned. It is not an AI tool: the assistant reads a refusal from
its review plan.

`ui.review.plan` answers on the request loop like any other kind. A desktop
dry run sends it with `preview: true`: the daemon checks the arguments, the
book's input version and the operations' shape, copies the book in memory
and answers later from a `kassiber-review-preview` worker, so other requests
are served while the book recalculates. The answer is the same artifact a
plain plan returns, matched by `request_id`. A newer preview that passes
those checks cancels the previews still running. Every path that lets go of
the open book cancels them too and waits for each to answer: locking,
creating or selecting a project, changing or setting the passphrase,
restoring a backup and shutting down. A cancelled preview answers
`review_plan_cancelled` at its next step (between the rebuild's read,
computation and effects); the steps inside applying the operations are not
interruptible, so a stop can wait for one rebuild. Plans without the flag
are unchanged, and the assistant's plans refuse `preview` like any argument
they do not take.

`ui.review.worklist` is the AI-only bounded accounting queue. It composes
report readiness, quarantine, stale edits, transfer candidates, and heuristic
loan locks by default; commercial and source-funds sections are opt-in
categories. Its readiness section omits the collateral blocker's
`group_count` and `transaction_id`.

Approval and Auto ask once per answer for the first profile list or
book-set overview. Full access authorizes these reads without a prompt.
Both reads are limited to the original workspace and keep every book
boundary visible. When shown, the consent record has
`can_allow_session: false`. An explicit
`allow_session` response is reduced to `allow_once`. Denial and timeout
apply to both tools for the rest of the answer. The daemon ignores any
caller-supplied `options.provider_session_id` and never resumes a native
session that received cross-book data.

`ui.journals.quarantine.groups` (quarantine counts and msat totals by reason
and root cause, with a journal-state-bound member cursor) and
`ui.transactions.verify` (a transaction against its stored chain graph, no
network) are AI- and MCP-only reads, absent from `SUPPORTED_KINDS` and the
desktop invoke allowlists; the CLI reaches the same core through
`journals quarantine groups` and `transactions verify`.
`ui.journals.quarantine.resolve` also takes a `root:` `group_id` and returns
`dependents_cleared` and `quarantine_delta` after its reprocess (see
[AI](ai.md)).

`ui.wallets.utxos` accepts `{"wallet":"<wallet id or label>"}` and returns the
active local UTXO inventory for one wallet. Rows include outpoint, txid, vout,
asset, amount, confirmation status, block/time when known, address or safe
receive/change label, branch/index when known, and first/last-seen freshness.
The coins of a BTCPay store's on-chain wallet come from
[its last sync](backends.md#coins-of-a-btcpay-wallet), with
`wallet.sync_mode = "btcpay"`; `freshness.failure` names why the latest list
failed (`permission`, `not_served`, `unreadable`, `unreachable`) while the
older rows stay.
Wasabi-imported wallets also include privacy-accounting fields such as
`anonymity_score`, `spent_by`, `excluded_from_coinjoin`, and `key_state`; the
AI variant drops addresses, labels, branch/index values, and anonymity-history
details.
An optional zero-based integer `inventory_page` selects up to 500 outputs in
stable chain order. For an explicit request, a supported inventory echoes the
applied `inventory_page` at the top level, even for page zero or an empty page.
Omitting the field returns the original first sample without the echo.
Reject a missing or different page number before appending rows. Older daemons
can silently ignore the request. Each request reads the active book, wallet,
rows, totals and freshness in one database snapshot. Separate requests can
observe different refreshes.
The row payload is capped and includes `summary.returned_count`,
`summary.count`, `summary.truncated`, and `summary.row_limit`; asset totals and
freshness counts are computed against the full active inventory, not just the
returned rows. The response includes backend name/kind only; it never returns
descriptors, xpubs, backend URLs/tokens, raw wallet config, wallet files, or raw
backend payloads. AI-facing UTXO rows further redact address, label, branch,
and index details. Unsupported sources return
`support.status="unsupported_source"`. Liquid wallets return
`support.status="liquid_unblind_blocked"` unless their descriptor material can
unblind and account for outputs locally.

`ui.privacy_hygiene.snapshot` is the read-only Phase-1 privacy-tells surface.
It accepts optional `{"wallet":"<wallet id or label>", "transaction":"<id or
txid>", "limit": 50}` arguments and returns advisory privacy tells, risk
counts, unknown counts, wallet rollups, transaction rows to review, and coverage
counts. Every finding carries `evidence_level` (`ground_truth`, `reviewed`,
`imported`, `heuristic`, or `unavailable`), remediation text, and attribution
(`user_wallet`, `counterparty`, or `local_data`). Inbound counterparty-side
tells remain visible as context but do not increase the receiving wallet's risk
weight. The engine is local-only over already stored `transactions.raw_json`
plus `wallet_utxos`: it never fetches missing prevouts, calls explorer/entity
APIs, or widens exposure through a public backend. Bitcoin rows with local
`vin`/`vout` get single-transaction heuristics such as common-input, round
amount, fee/RBF, script-type mix, change, wallet-fingerprint, OP_RETURN, and
CoinJoin/PayJoin boundary evidence. Graphless imports, current Bitcoin Core
detail rows, and confidential/incomplete shapes degrade to address-level
coverage or `not_analysable`; missing transaction refs return explicit
`not_found`. The daemon does not return raw JSON, addresses, scriptPubKeys,
descriptors, xpubs, backend URLs, tokens, wallet config, branch/index details,
or derivation paths. Privacy heuristics are advisory only and never mutate tax
lots, exclusions, balances, transfer pairs, or source-funds state. Cross-wallet
adversary reconstruction, peel chains, Boltzmann entropy, coin-selection advice
or fingerprinting, and PSBT pre-broadcast checks remain out of this Phase-1
surface.

`ui.transactions.history` and `ui.activity.history` read redacted,
append-only metadata edit events from the same local database as transactions.
They include stale-report summary metadata by default; callers that only need a
timeline page can pass `include_stale=false` and use `ui.activity.stale`
separately so the first page is not coupled to profile-wide stale aggregation.
On the first page of `ui.transactions.history`, the desktop can pass
`include_event` with a saved edit ID. If the edit lies outside that page,
`included_event` returns it under the same transaction, filters and redaction
rules. The page and cursor remain unchanged. The AI tool uses normal paging.
`ui.activity.stale` summarizes edit events that happened after the last journal
processing run so report-readiness prompts can explain why reports are stale.
`ui.transactions.history.revert` applies a selected field or event snapshot as a
new forward metadata edit; it never updates or deletes prior history rows.
For the desktop exclusion notification, pass `require_current_exclusion=true`,
`field="excluded"`, the saved transaction and event IDs, and `expected_scope`.
The service takes the writer lock before checking that the transaction is
still excluded and that the event is the last edit to that field in append
order. A superseded exclusion returns `conflict` without a write. Edits to
other fields do not invalidate the action. Older daemons reject the extra
argument. Never retry a failed notification action as an unguarded revert.
Explicit history restores, including CLI and assistant restores, omit this flag.
To undo any other announced edit as a whole, pass `require_current=true`
without `field`, again with `expected_scope`. It returns `conflict` once any
field of that edit has been written again. The assistant cannot send it.

`ai.providers.set_api_key` accepts
`{"name":"provider","api_key":"..."}` or `{"name":"provider","api_key":null}`.
It is the desktop API-key rotate/re-enter path. The terminal envelope is
redacted and contains `has_api_key` plus `secret_ref.{store_id,state}`, never
the raw key. `ai.providers.move_api_key` accepts
`{"name":"provider","store_id":"sqlcipher_inline|macos_keychain|windows_dpapi|linux_secret_service"}`
and moves an existing provider key through the desktop-only native-store bridge.
OS-backed refs that cannot be read return `secret_ref_unavailable` with
`details.refs` and a Settings repair path. Interactive bridge requests
(`get`, `set`, `delete`) wait up to 60 seconds. Metadata requests wait up
to 15 seconds. A missing key can recover on an existence check or an
explicit use within the same book and provider namespace. Moving a key
into the book requires a successful native deletion before commit.
`ai.providers.create` and `ai.providers.update` reject caller-supplied
`api_key`; desktop callers set or rotate keys through
`ai.providers.set_api_key`. `ai.test_connection` accepts a typed key for that
one test. That test leaves the saved key, detected format and model list
unchanged. Without a typed key it reuses a saved provider's key only
on that provider's own origin (scheme, host and port). `ai.providers.update`
drops a stored key when `base_url` moves to another origin without a new key,
and keeps it for a path change on the same origin.

Provider envelopes carry the HTTP wire format: `api_format`
(`auto|responses|chat_completions`), `detected_api_format`
(`responses|chat_completions|null`), and the derived `effective_api_format`
(`null` for a CLI agent). `ai.providers.create` and `ai.providers.update`
accept `api_format` and `detected_api_format` (the latter so a form can save
what its connection test found); `clear` may name `detected_api_format`.
Envelopes also carry `omit_store_field` (boolean, `false` by default), the
user's explicit choice to send an HTTP provider's Chat Completions requests
without `store: false`; create and update accept it as a boolean, and it is
refused for a CLI agent. An update that changes `base_url` without restating
it resets it to `false`. A chat whose endpoint refuses `store: false` fails
with `ai_store_refused` and is never resent without it.
Envelopes carry `agent_access` (`full|restricted`, `full` by default); create
and update accept it. Chat honors this grant on every route, including
loopback. See [agent access](ai.md#agent-access).
`ai.test_connection` accepts `base_url`, `api_key`, `kind`, `provider`,
`api_format`, `model`, `omit_store_field`, and `acknowledged` (an off-device target is refused
with `ai_remote_ack_required` before any request unless it is `true` or the
named saved provider is acknowledged as remote or TEE), and returns
`base_url`, `model_count`, `models`,
`check_kind`, `api_format`, `detected_api_format`, `tools_accepted`,
`store_accepted`,
`detection_saved`, and `probe` (`status`, `reason`, `model`, `finish_reason`);
`probe.reason: "no_model"` means generation was not checked, which callers must
not present as success. The semantics are in [the AI
reference](ai.md#connection-test).

On the Rust backend, `kind` may also be `cli_proxy` (a CLIProxyAPI server; see
[CLI proxy providers](ai-cli-proxy.md)). Such a provider takes no
`api_format`, `detected_api_format` or `omit_store_field`, and its
`effective_api_format` is `null`. Its `ai.list_models` rows add `api_format`
(`null` with `unsupported_reason` for a model Kassiber cannot chat with), and
`prefix` and `base_model` for a `<prefix>/<model>` id, and
its `ai.test_connection` result adds `models_saved` and `probe.api_format`,
with `probe.reason` `model_not_listed`, `not_a_chat_model` or `unknown_family`
for a model it did not ask. `ai.chat` on it fails before any request with
`ai_cli_proxy_models_unchecked`, `ai_cli_proxy_model_unknown` or
`ai_cli_proxy_format_unknown`.

`ui.profiles.switch` accepts `{"profile_id":"..."}` and updates the active
group / book (`context_workspace` / `context_profile` internally) after the
database is already unlocked. It does not create a per-book passphrase
boundary. SQLCipher encryption is database-level.

`ui.profiles.separate_plan` and `ui.profiles.separate` are local desktop
admin operations. Neither is an AI or MCP tool. Both require the open
book’s `expected_scope`. The plan returns a revision, label, file count
and counts of wallets, transactions and attachments. Applying requires
the same revision, `confirm: "MOVE"`, the current label in `confirm_profile`,
a new public set `name`, and `new_passphrase_secret` (at least 12 characters).
Local authorization requires `auth_response.passphrase_secret` for the
source database or `auth_response.plaintext_move_ack` of `MOVE BOOK` for
a plaintext source. Success switches the source session to a remaining
book and returns `moved`, `project_id` and `cleanup_required`. If cleanup is
required, check the old attachments directory for remaining copies.
See [storage and sharing limits](privacy-and-security.md#local-storage).

`ui.profiles.create` accepts `{"workspace_id":"...","label":"..."}` and creates
a new book in that group. `workspace` and `profile` remain the daemon/API
names for group and book. It inherits fiat currency, tax country, long-term
period, and gains algorithm from the active book in that group when available.
Otherwise it uses the first book in the group, then generic EUR/FIFO defaults for
empty groups. It can also accept `source_profile_id` to copy those settings from a
specific book in the same group. A book of the same country also keeps the
source's own tax calendar. Wallets, accounts/buckets, and transactions are
not copied. The new book becomes active.

`ui.profiles.settings` (read) accepts `{"profile_id":"..."}` (any book, not
only the open one; the open book without it) and returns that book's
settings and the choices its country allows: the projection in
[book settings](tax.md#book-settings). `ui.profiles.update` accepts
`profile_id` and any of `tax_country`, `gains_algorithm`,
`cost_basis_pool_scope`, `fiat_currency` (strings), `tax_long_term_days`
(an integer), `require_coarse_review` and `bitcoin_rail_carrying_value`
(booleans), `tax_year_start` and `timezone` (strings; `"default"` for the
country's), and `dry_run` (a boolean). Every value is validated against the
country registry before anything is written; a dry run writes nothing and
returns the preview (`changes`, `journals`, `filed_reports`, `readiness`,
`price_currency_holds`, `tax_calendar_reset`, `settings`). Without
`dry_run` the answer is `profiles get`'s projection of the book, with
`price_currency_holds` when the currency changed and `tax_calendar_reset`
when a region switch dropped the book's own tax calendar. Refusals carry
the codes `validation`, `method_scope_unsupported`,
`tax_year_start_invalid`, `tax_year_start_locked`, `timezone_unknown` and
`timezone_locked`. Renaming stays `ui.profiles.rename`. The CLI's
`profiles settings` and `profiles configure [--dry-run]` are the same
reads and changes.

The local book form requests `include_wallets: true` on a settings read
to populate the group picker. Only this read includes `wallet_choices`,
the selected book's wallet IDs and labels. Assistant and MCP calls cannot
request this field.

The update also accepts integer `max_rate_age_minutes` (1–1440).
For [planning](tax-variants.md), send `profile_id` and `compare` to
`ui.profiles.settings`. Pass a scenario array, `saved`, `saved:N`
for one rule against current inputs or `revision:N` for exact replay.
Specific lots and portfolio values always require the original inputs.
The desktop can also send `compare: {"sale_year":2024,"index":0}` with
`expected_input_version` to explain one sale. The zero-based index
selects a sale in projection order within the capital gains report's
tax year. The count and index include only engine-classified sales whose
taxability has not been turned off. Gifts and donations are excluded.
The `sale` object gives the count and, when available, the
active figures, alternative pool figures and per-sale gain difference.
Each side includes up to 100 lot portions with a truncation flag.
Remaining basis covers the entire projection. Subsequent reads pass
`expected_snapshot` from the first read. This local projection is
separate from the assistant's aggregate comparison.
`compare: {"sell":{"amount":"0.1"}}` (also as text, from the CLI) plans one
future sale and returns `planned_sale` instead
([fields](tax-variants.md#planning-a-sale)). The assistant and MCP use
`ui_reports_plan_sale` instead. Two refusals differ: `comparison_blocked` means the book has open
issues, `scenario_blocked` that only the tried rules leave rows unresolved.

For scenario comparisons and saves, `include_activity: true` returns the
first 100 changed rows per variant in chronological order with row ID
as the tie-breaker. Pass `activity_offsets` (one nonnegative row offset
per variant), `expected_input_version` and `expected_snapshot` to read
another window. Each variant includes its `offset` and full
`changed_count`. The desktop pages through the returned `changes` locally.
`activity.window` gives the block size. The optional projection adds
`activity.events` keyed by projection row ID, covering the returned
changes and up to 100 matched source portions per side of each change.
An `adjusted_disposal` gives the sale-wide totals after adjustment. The
original disposal legs remain available for lot inspection. Activity
totals use the adjusted amount once. Further portions set `lots_truncated`
on the affected leg. Changes in
display limits never change the totals or the canonical ID-ordered digest.
These lookups use the full projection even beyond the 250 technical
references. Dates follow the report calendar. The optional clock names
the book zone or retains the source offset. The instant is a sort key.
`activity.effects` follows variant order and keys each before, after
and delta by row ID. A mixed income and disposal row has a null effect
and its legs remain separate. This context is excluded from revision
hashes, saved summaries and the AI tool.

To save a single scenario send `save_variant` to `ui.profiles.update`
with the book ID, `expected_input_version` and `expected_snapshot` from
the comparison's `input_version` and `snapshot_sha256`. The open book
also carries `expected_scope`. Keep active policy changes separate.
Stale inputs or a changed snapshot require a new comparison.
The desktop also sends `expected_input_version` on both the preview and
application of active settings. Changes after preview require fresh review.

`ui.workspace.create` accepts `{"label":"..."}` and creates an empty group
inside the current database. The daemon makes this workspace current and
clears the active book until the user creates or switches to a book. A new
book set uses `ui.projects.create` and has a separate database.
Encrypted creation initializes and verifies the database in a temporary
directory before publishing the new folder and selecting it in the catalog.
An encryption failure leaves the previous selection unchanged.

`ui.workspace.delete` accepts
`{"confirm":"DELETE","confirm_workspace":"..."}` for the current group.
Encrypted databases require `args.auth_response.passphrase_secret` and
plaintext databases require `DELETE LOCAL DATA`.

`ui.profiles.delete` accepts
`{"profile_id":"...","confirm":"DELETE","confirm_profile":"..."}` for any book
of the open set, with the same authorization. `confirm_profile` must be the
exact label the store holds for that `profile_id`. In one transaction it
removes the book's rows in every table, its saved chats and per-book settings,
and its group when that was the group's last book; other books' rows are
compared before and after, and a difference rolls everything back. Its
attachment files go after the commit, except a file another book also names;
`files_left` counts files that could not be removed. Deleting the open book
opens another one (`activeProfileId`, `activeWorkspaceId`, `activeChanged`).
The only book of a set is refused with `last_book`.

`ui.profiles.reset_data` accepts
`{"confirm":"RESET","confirm_profile":"...","clear_shared_rates":false,"wipe_everything":false}`
for the current book. It keeps the current group, book, bucket/account
rows, wallet connection rows, configured backends and every decision and
document, then deletes synced transactions, journals and observer state. It
also empties every wallet source's sync checkpoint (keeping its pause and
report-blocking flags, marked stale with `book_data_reset`) and each wallet's
last sync time, so the next sync re-imports every wallet's history in full,
retired wallets included (see [backends](backends.md)). Kept decisions bind
again as the resync brings their transactions back; one whose transactions
are missing or changed is held with the quarantine reason
`book_reset_decision_held`. The response reports `mode`, `removed`, and
`decisions` (kept counts); see [book reset](book-reset.md) for the table
inventory, the stable binding and the envelopes. `wipe_everything` set to
the boolean `true` is the separate blank-book action: it also deletes
decisions, documents, attachment files and any decisions an earlier reset
still keeps. The global local fiat-rate cache is shared across books in the
data root and is only cleared when `clear_shared_rates` is the boolean value
`true`; string values such as `"false"` are rejected for either flag. Like
other sensitive local-data changes, encrypted databases require
`args.auth_response.passphrase_secret` and plaintext databases require
`DELETE LOCAL DATA`.

`ui.backends.options` returns safe backend setup choices for desktop forms. It
lists configured backend names, kinds, chain/network metadata, presence flags,
and default state, but does not expose exact endpoint URLs or tokens. The
reserved Bitcoin Core name and supervisor endpoint together yield a
`managed_core` flag so wallet pickers can identify the internal node.
`ui.backends.create` / `ui.backends.update` can mark a backend with
`silent_payments=true` and store either `silent_payment_scan_file` for a local
scanner result or `silent_payment_scan_path` for an explicitly selected
server-assisted scanner API. The file/path values are backend config, not
normal safe output fields. Desktop forms may send replacement values, but
`ui.backends.list` / `ui.backends.options` expose only the safe capability bit
and presence-style metadata, never the saved scanner path itself.
`ui.backends.core_files` is a desktop-only local read for Core setup.
It checks the default directories or the optional `core_folder` and returns
unverified `candidates` with a loopback URL, network, authentication source,
and an editable cookie path or opaque Basic login reference. It never opens
the cookie file or connects to a server. Selecting Core uses this request.
The desktop tests the chosen configuration only on explicit confirmation.

The separate `ui.backends.detect_core` action probes common local Bitcoin Core RPC endpoints with
default cookie-file locations plus local `bitcoin.conf` RPC settings and
returns candidate URL/network/auth-source metadata without cookie contents.
When `bitcoin.conf` contains `rpcuser`/`rpcpassword`, the daemon may use those
credentials internally to prove reachability, but the response does not include
the username or password. Basic-auth and cookie-file candidates include an opaque
`credential_ref` for local probing, creation, update or onboarding. An
optional `core_folder` restricts discovery to a selected data folder. Saving
re-resolves the current configuration, checks the endpoint and network and
removes conflicting authentication fields. For a custom Bitcoin Core backend,
`ui.onboarding.complete` also accepts `backend.cookiefile` or both
`backend.username` and `backend.password`. The three login modes are mutually
exclusive. Older clients may omit the login and complete it in Settings.
A Bitcoin Core name conflict reports `details.field = backend_name` and may
include an unused `details.suggestion`. The client must still submit the
new name for validation.
References exclude passwords
and are not a session credential cache. Renderer-supplied `config.cookiefile`
paths for tests and desktop-created Bitcoin Core backends require a direct
loopback RPC URL without a proxy and a `.cookie` file in a [Core data folder](backends.md). Outside the
platform defaults the file must sit beside `blocks` and `chainstate`. Settings
receives only `has_cookiefile` for a saved path. Basic auth can also be
entered explicitly. `ui.backends.bitcoinrpc.test` probes
a saved or inline Core RPC backend with `getblockchaininfo`, `getnetworkinfo`,
wallet RPC, `getblockfilter` and `getindexinfo`. It reports `tip_ready`,
`verification_progress` (fraction), `best_block_time`, peer count, pruning,
wallet RPC access and individual index states. Optional measurements may
be null. For an explicitly connected or selected node, a client can request
`status_only: true` with the saved name in `status_backend`, bound to
`expected_url`, `expected_proxy` (empty for direct) and its book scope.
Omit `backend`, `url` and `credential_ref` so older daemons cannot run a full
probe. Status requests reject overrides and skip wallet, filter and
prune-date reads. It retains the applicable mainnet split check. Route
comparison normalizes host case, preserves RPC path case and masks proxy
credentials. An endpoint with hidden URL components cannot use status reads.
Core login failures use `bitcoinrpc_auth` for HTTP 401/403 and
`bitcoinrpc_cookie` for an unreadable or malformed cookie. A
saved backend can be probed with an unsaved `url` so an edited endpoint is
testable before saving, but credentials stored for the saved endpoint are
dropped when that URL addresses a different scheme/host/port: the caller
re-supplies auth for the host it wants to reach.
Both endpoints are desktop mutating kinds because they touch local RPC/cookie
state and are not AI tools.

<a id="wasabi-on-this-computer"></a>

`ui.backends.wasabi.find` and `ui.backends.wasabi.history` (`wallet`) read the
Wasabi running on this computer, each only on its own request
([what they read](imports.md#wasabi-wallet)). Both answer with a `state`. A
situation the user can resolve is a state, not an error: `not_installed`,
`rpc_off`, `remote_address`, `other_network` (with `network`), `not_running`,
`busy`, `login_refused`, `not_loaded`, `not_found`, `unexpected_answer`. With `ready`,
`find` returns the wallet names in `wallets`; `history` returns `wallet`,
`transactions`, `coinjoins`, `unconfirmed`, `first`, `last`, `syncing`,
`coins_unavailable`, `read` and `same`. `same` is the wallet of the book whose
history this is, or null: `wallet_id`, `wallet`, `known` transactions, and
whether the history can be imported there (`update`).

The history itself stays in the daemon's memory: a long one is larger than a
request line may be. `ui.wallets.import_file` takes the id in `read` as
`wasabi_read` instead of `source_bundle` and records the run. The daemon holds
one history, for the book it was read in, until it is imported, another is read
or the book closes; then the id answers `wasabi_read_expired`. Neither request
stores anything, and no reply contains the RPC login or key paths.

`ui.backends.wasabi.keys` (`wallet` as Wasabi names it, `into` the wallet of the
book, `expected_scope`) reads the public keys of that wallet's SegWit and
Taproot accounts and adds those the book's wallet does not watch yet. It answers
the same states, and `ready` with the number `added`, never a key. None of the
three is an AI tool.

`ui.wallets.read_public_export` is a local, desktop-only read requiring
the unlocked book and matching `expected_scope`. Supply exactly one of
`source_file`, `wallet_material` or a Smart Import `inbox` selection. For a bare extended key, resubmit
the returned `bare_key` as text with an explicit `script_type`.
The book selects the Bitcoin environment, with mainnet for an unbound
book. Supported inputs include public Core descriptor lists, Sparrow
descriptor text, Specter DIY exports, BIP84 account keys with origins,
supported watch-only Electrum files, existing native P2WSH policies
in Caravan or Coldcard format, and the BBQR or BC-UR frames of such an
export, one per line. A refused QR capture sets `details.reason`:
`not_a_wallet`, `private_key`, `cosigner_key`, `mixed_frames`, `too_large`,
`missing_frames` or `unreadable`. Any other export with a private key or
recovery words sets `private_key` too. Plaintext BSMS records must match their
first address and any explicit change branch. The result contains the
network and one or more accounts with canonical public material, script,
optional threshold, key origins and first addresses. The user selects
one account before saving through `ui.wallets.create`. The desktop keeps
this reply out of its general read cache. Pass the selected canonical
`wallet_material` unchanged. A Core list with a single receive `/0/*` row
stays a one-row list so preview and save preserve its receive-only scope.
A standalone `/0/*` descriptor keeps the existing implicit change branch.

`ui.wallets.create` is the desktop connection setup path for local/imported
wallet sources. It accepts `label`, `kind`, and the same wallet config fields
the CLI stores (`backend`, `chain`, `network`, `descriptor`,
`change_descriptor`, `source_file`, `source_format`, `store_id`,
etc.) and returns the redacted wallet row. A `bisq` wallet also takes
`companion_file` (the Funds > Transactions export) and optional `timezone` (the
exporting computer's IANA zone), stored as `source_companion_file` and
`source_timezone`. Desktop callers can pass
`wallet_material` instead of separate descriptor fields; the daemon recognizes
common descriptor export shapes, including plaintext BSMS descriptor records,
and stores receive/change descriptors when the material contains both.
For `kind="silent-payment"`, callers pass `sp_descriptor` plus one scan
birthday field (`sp_scan_start_height` or `sp_scan_start_date`) or explicit
full-history acknowledgement (`sp_full_history` with
`sp_acknowledge_full_history_warning`). Server-assisted scan mode also requires
`sp_acknowledge_server_warning`. The stored `sp_descriptor` is secret-bearing
watch-only privacy material and never appears in normal list/get/UI/AI payloads;
the redacted wallet row exposes only safe state such as material format, scan
mode, start point, and full-history flag.

`ui.wallets.import_samourai` is the desktop Samourai/Whirlpool watch-only path.
It accepts `label`, optional `backend`, `network`, and `gap_limit`, plus exactly
one public source-set input: `source_set_file` containing explicit
descriptor/xpub sources, or inline `source_set` from the Add Connection form.
Backup files, recovery words, passphrases, and other secret-bearing material are
not accepted. The response returns a redacted logical group plus child wallet
summaries and safe warnings; it does not return descriptors, xpubs, PayNym
secrets, backend URLs, tokens, or raw file payloads.
Samourai descriptor source sets need a receive descriptor per scanned section.
When neither an explicit `change_descriptor` nor a multipath (`<0;1>`)
expression is supplied, Kassiber synthesizes the standard `/1/*` change chain
from the receive descriptor, so internal/change coverage is never missed.

`ui.wallets.preview_descriptor` is a read-only helper for the connection
setup form. It accepts `wallet_material` (or explicit `descriptor` /
`change_descriptor`), optional `chain`/`network`/`count` (1–20, default 5),
and returns the first N derived receive addresses plus the first change
address when present. The daemon does not persist anything; callers use the
preview to confirm a descriptor produces the expected wallet before
committing.

<a id="review-operations"></a>

`ui.wallets.import_file` accepts `wallet`, `source_file`, and `source_format`
for wallet-scoped CSV/JSON imports, and `changed_rows` (`skip` or `import`),
the answer to an `import_changed_rows` refusal
([re-importing a newer export](imports.md#re-importing-a-newer-export)).
For both this request and `ui.connections.exchange.sync`,
`error.details.rows` contains up to 20 examples. The desktop uses
`occurred_at`, `asset`, `stored_amount`, `file_amount`, `stored_fee` and
`file_fee` to show the differences. Both values in a pair are exact decimal
strings in the indicated asset. For a sync the file fields hold the exchange's
values. The desktop returns `error.details.changed_rows_digest` as `args.changed_rows_digest`
with its answer. The daemon checks the wallet, source format and all
unresolved differences again before writing. A changed set produces a new
question. If the differences disappeared, the old answer is invalid.
A saved error code alone cannot authorize an answer. Older clients that
pass a choice without the digest retain the CLI's explicit option.
`source_format="bisq_csv"` requires `companion_file`, accepts an optional `timezone`, and
imports the [Bisq](../exchanges/bisq.md) escrow ledger in full mode, with
`wallet` optional. Wallet CSV import results include `inserted_records`,
`updated_records`, and `unchanged` so the desktop can show what changed after
an exchange CSV import, `updated` when above zero, and `corrections_ignored`
and `changed_rows` when there is something to report. For
`source_format="bullbitcoin_csv"` or `source_format="coinfinity_csv"`, `wallet`
is optional. The default `mode="relevant"` treats the export as book-wide
exchange evidence and enriches only unique matching transactions in the active
profile. `mode="full"` imports all normalized provider rows into the selected
or default provider wallet as excluded evidence, then flags each row as
`matched`, `unmatched`, or `ambiguous` against this book's wallet transactions.
`source_format="binance_supplemental_csv"` follows the same exchange-evidence
contract, defaults to a `Binance` provider wallet in full mode, and returns
`binance_rows`.
`source_format="bullbitcoin_wallet_csv"` is different: it imports Bull's
unified mobile wallet transaction export as active wallet-scoped BTC/LBTC/
Lightning activity, returns `bullbitcoin_wallet_rows`, skips failed/expired/
refunded and undated pending rows, books self-transfer rows as fee-only
outflows, holds unobserved payjoin, unproven Lightning, and negative-count
rows excluded for review, and redacts exported preimages before raw metadata is stored. Results
may add `bullbitcoin_wallet_skipped`, `bullbitcoin_wallet_review`, and
`warnings` (see [imports](imports.md#bull-bitcoin-wallet-csv)). Wallet config may include `bullbitcoin_wallet_network` (`bitcoin`,
`liquid`, or `lightning`) to split one unified export into separate source
wallets; filtered results also include `bullbitcoin_wallet_rows_total` and
`bullbitcoin_wallet_network`. Coinfinity imports return `coinfinity_rows`. For
`source_format="21bitcoin_csv"` imports active custodial ledger rows into the
selected or default `21bitcoin` wallet. Its BTC deposits and withdrawals keep
stable provider row ids because the export has no txid; one fitting movement of
an owned wallet links them automatically by amount and time, several hold the
row for the owner's pick, and none leaves its own treatment
([custody resolution](custody-resolution.md#exchange-movements-without-a-txid)).
A provider's rows never import into another platform's wallet (one of
another platform's kind, or a generic wallet bound to another platform);
that is refused with `wallet_kind_mismatch`, while an unbound generic
wallet takes them ([imports](imports.md#provider-wallet-kind)).
`source_format="pocketbitcoin_csv"` follows the Bull Bitcoin mode
contract, uses a default `Pocket Bitcoin` wallet in full mode, and returns
`pocketbitcoin_rows`. Because Pocket's CSV does not expose the blockchain txid,
relevant-mode matching uses the net BTC amount, direction, asset, and nearby
timestamp. `source_format="relai_csv"` follows the same
mode contract and returns `relai_rows`. `source_format="traderepublic_csv"`
imports the in-scope crypto rows of a Trade Republic export as active ledger rows into
the selected or default `Trade Republic` wallet and returns
`traderepublic_rows`. `source_format="strike_csv"` imports active Strike platform ledger
rows into the selected or default `Strike` wallet, including exchange buy/sell
rows plus Lightning and on-chain wallet activity. It keeps Lightning payment
hashes when exported, skips fiat-only platform rows, and returns `strike_rows`.
`source_format="ledgerlive_csv"` imports Ledger Live BTC/LBTC `IN`/`OUT` rows
as wallet movement only, ignores informational countervalues, redacts account
xpub columns from raw metadata, and returns normal wallet import counters.
`source_format="wasabi_bundle"` imports sanitized Wasabi RPC/export bundles
into a wallet-scoped `wasabi` source, returns `wasabi_transactions`,
`wasabi_coins_observed`, `wasabi_coins_active`,
`wasabi_coins_marked_spent`, `wasabi_payments_in_coinjoin`,
`wasabi_wallet_json_present`, and `wasabi_listkeys_count`, and stores only safe
Wasabi wallet metadata plus durable UTXO anonymity evidence. Raw wallet JSON,
full key paths, public keys, xpub/extpub material, encrypted secrets, and
backend URLs remain outside daemon/UI/AI outputs.
With `record_run: true` an inline Wasabi bundle records an import run that can
be undone.
The result also includes `matched`, `skipped_unmatched`, and
`skipped_ambiguous` in relevant mode, or `matched`, `unmatched`, `ambiguous`,
`excluded`, and `reconciliation_records` in Bull Bitcoin/Coinfinity/Pocket/Relai full
mode.

No desktop screen starts this flow since the Transactions page's photo/PDF
dialog was removed; the staging and kinds below remain for the next entry
point. `internal.document_import.stage` takes a natively picked path; it is
supported by the daemon but intentionally absent from the desktop allowlist.
It keeps the canonical source path in a bounded, expiring, process-local
daemon session and returns only an opaque `document_token` plus safe
filename/type metadata. `source.kind` is `spreadsheet`, `delimited`, `pdf` or
`image`. `purpose: "chat_attachment"` accepts exports as well as images and
PDFs; without it only images and PDFs are staged. The daemon keeps at most
sixteen staging grants, enough for a chat's eight files and a document
import.

The admin-only `ui.chat.workspace` requires the active workspace and
profile in `book`. The desktop also supplies `expected_scope`. `list` returns
encryption status and metadata. In an encrypted book, `keep` takes a live
daemon-owned chat upload token. `read` takes a stored id and byte offset
and returns up to 256 KiB as hex with the whole-file SHA-256. The desktop
checks the identity, length, offset and digest before use. `rename` and
`delete` require the previous filename and id. No action accepts a local
path. The read-only `imports` action pages through the current profile's
import batches. Empty `format` lists wallet and format groups. Supplying
`wallet` and `format` lists individual batches. `search` filters before
paging. `page` is zero-based with 50 entries per page and `more` indicates
a following page. It returns metadata only. A saved analysis receipt uses `kassiber-workspace-<id>.<format>`
to reopen the same copy across renames. No model tool exposes this API.

`ui.chat.attachments.upload` stages a file without a path; the desktop sends
every chat file the user picks or drops this way, so no path leaves the app.
The first
chunk names the file (`filename`, `total_bytes`) at `offset` 0; later chunks
send the returned `upload_id` and the next `offset`. Each `chunk_base64` holds
at most 512 KiB, and the whole file at most 25 MB of a chat file type.
Partial replies are `{complete: false, upload_id, received_bytes}`; the last
one returns `{complete: true, document_token, source}` like the picker. The
bytes stay in memory behind the scoped grant. A preview can share that
buffer. Internal parser references cannot name filesystem objects.
Out-of-order, oversized or abandoned uploads are refused and removed. It is an
AI runtime kind, so the AI switch refuses it.

`ui.wallets.document_import.preview` accepts that `document_token`, optional
`provider`, optional `model`, `confidence_threshold`, `max_pages`, and an
optional contiguous `pages` range such as `2-6`. Raw path, draft, and row fields
are rejected. PDFs within the page budget are rendered completely; longer PDFs
require an explicit range, and the result reports total/rendered pages plus
whether the selection is complete. It is read-only, but it calls a local AI
model, so the desktop gates it through `AI_RUNTIME_KINDS`. The daemon stores
the normalized rows, source hash, selected page set, and active profile currency
in a new immutable preview session and returns its fresh token; the renderer
response omits the source path. A later preview therefore cannot change an
already-reviewed snapshot. Non-loopback or non-local providers are rejected,
and missing local vision/OCR models return
`document_import_model_missing` with Ollama model recommendations.

`ui.wallets.document_import.import` accepts `wallet`, `document_token`, and a
required `selected_row_ids` list. It rejects raw paths, renderer drafts/rows,
quarantined-row overrides, and attachment-policy overrides. Selected ids must
belong to ready rows in the daemon-owned preview. The daemon verifies the
stored source hash against the current file before writing, copies the source
into managed attachments for every inserted or enriched transaction, and
consumes the session only after a successful import. Both preview and import
use the long-running supervisor budget because local OCR and multi-row evidence
copying can exceed 15 seconds. A daemon restart, project switch, or expired
session requires selecting and previewing the document again. The public success
result omits both the original source path and managed attachment relative paths.
OCR requests bypass ambient HTTP proxies and reject off-origin redirects. PDF
rendering/page inspection has a hard timeout plus per-page geometry and byte
budgets before any raster is base64 encoded; model ids match exact installed
tags; preview and import cap row counts; and import hashes/copies a stable
source snapshot. Row ids are derived from source bytes and normalized economic
facts, so model response reordering cannot duplicate a retry. Every populated
accounting field requires cell confidence.
Unsupported assets, non-positive amounts, invalid/negative fees, invalid or
non-positive fiat facts, missing/mismatched fiat currencies, and source pages
outside the rendered set stay quarantined,
while projected managed-evidence copies have a bounded storage budget.

`ui.connections.sources` returns the daemon's authoritative catalog of
supported wallet kinds (with summary/config-fields metadata) and the
recognized import `source_formats`. The desktop catalog stays the source of
truth for icons, copy, and ordering, but uses this list to verify it isn't
advertising a "ready" connection backed by a wallet kind or import format
the daemon does not implement.

`ui.connections.btcpay.create` applies a reviewed BTCPay setup. The desktop
always sends `mode: "account"` with `label`, either a saved `backend` or inline
instance credentials (`backend_label`, `server_url`, `api_key`, and the
`network` that discovery detected), `routes`, and `sync_provenance`. Each route
names `store_id`, `payment_method_id`, and an `action`:

- `wallet_source` creates a `custom` wallet that imports BTCPay's confirmed
  wallet history. The wallet config records the payment method's chain, the
  detected network, and the store wallet's `wallet_fingerprint`.
- `existing_wallet` adds a `btcpay_provenance` route to the wallet named in
  `wallet`. The wallet keeps its own descriptor/file sync. An optional
  `store_name` is display metadata. Setup refreshes the name across the
  store's existing mappings for that backend and store ID, even when the
  key exposes only some payment methods. BTCPay wallet sources cannot be
  mapping targets.
- `convert_bark` is a standalone `BTC-ARK` route for a saved backend with
  `sync_provenance: true`. The user confirms the discovered method's
  `bark_conversion` (wallet names, payment count and archive effect). Send
  its `id` as `conversion_id` and the optional display name as `store_name`.
  The core checks the plan before requests
  and again under the write lock. [Bark conversion](backends.md#bark-wallets-btc-ark)
  returns the synced wallet in `wallet_sources`, the confirmed plan in
  `bark_conversion` and the local import journal outcome in `journals`.
  If scheduling the journal step fails after commit, the wallet and
  conversion still return with `journals.status=failed`. Retry journal
  processing alone.
  A dry run performs no journal step.
- `payment_ledger` creates (or extends) a `custom` wallet with
  `source_mode: "payments"` that books the store's settled payments and
  completed payouts for Lightning/LNURL (one ledger per store) or a bitcoin
  plugin rail (one per rail). It is returned in `payment_ledgers`.
- `provenance_only` stores a walletless account route for invoices, payouts,
  and payment requests (Lightning booked by a connected node, shared wallets,
  on-chain stores a read-only key cannot import).
- `skip` removes invoice-only records routing for that store payment
  method. A named mapping can be detached by including its wallet.
  To leave a balance source unchanged, the desktop omits the route.

For a new wallet or ledger, the optional `store_label` suggests the store
portion of the generated wallet name. Setup can disambiguate a suggestion
that collides with an existing name. An explicit route `label` must be free.

The core validates the whole route set under the same writer lock that
protects the route changes. A waiting import sees the previous writer's
committed wallets and backends before it can create a source. The core
rejects duplicate `wallet_fingerprint` values within a batch and conflicts
with existing wallet sources, including sources on another backend with
the same store and method IDs. It also rejects plans that would book one
store rail's payments through two keys. Routes are written in one transaction.
After releasing the lock, the core fetches invoice and payout provenance
per store. It reports failures in `provenance` and keeps the saved routes.
The legacy `wallet_sources` and `existing_wallets` modes remain for older
callers. Inline credentials get a preliminary route check before the local
`btcpay` backend is saved. That save is separate from the route transaction.
If another import claims the same wallet or an explicit wallet label is
already taken, the backend can remain even though no routes were saved.
Reuse that backend or remove it before retrying with corrected routes.
Wallets only reference its name.

`ui.connections.btcpay.discover` accepts the same saved-backend or inline
credential shape, inspects the server with read-only Greenfield requests, and
returns the shared setup plan: `server` (version,
sync state, transport), `api_key` (scope, risk, excess permissions; never the
key), `stores` with per-store capabilities and missing permissions,
`payment_methods` with rail, settlement hint, `ledger_group`, detected network,
an opaque `wallet_fingerprint`, local ownership recognition (`owned_by`),
shared-wallet and other-key notes, per-action availability, and a
`recommendation`, plus `warnings`, `sibling_backends`, `existing_routes`,
`book_network`, `detected_network`, and `key_upgrade`/`key_read_only` guides.
Eligible alternatives to a shared on-chain wallet source can carry
`shared_source_priority`. The desktop uses the lowest eligible priority
among checked stores if no checked route already supplies or maps that
wallet. An explicit edit overrides an alternative. **Import stores** sends
the checked routes, then requests a refresh of the distinct returned wallets.
Turning off that refresh keeps the record import.
Configured stores carry a local `sync_state` (last attempt, last success, last
error code, `stale`); stale ones add a `stale_store_data` warning because
BTCPay never pushes updates. It reads
`/server/info`, `/api-keys/current`, `/stores`, each store's enabled payment
methods, and the on-chain address preview. It never requests payment-method
configuration, which carries derivation schemes and Lightning connection
strings. Preview addresses stay inside the core for fingerprinting and
ownership matching. Nothing is persisted.

`ui.connections.btcpay.key_guide` performs no network I/O. Given `preset`
(`read_only` or `wallet_history`), optional `store_scope` (`all` or `single`;
defaults `all` for read-only and `single` for wallet history), and either
`server_url` or a saved `backend`, it returns the required permissions, manual
steps, and a pre-filled `/api-keys/authorize` link the user opens in their own
browser.

`ui.connections.btcpay.test` sends a Greenfield GET using
the saved-backend or inline instance credentials plus `store_id` (and optional
`payment_method_id`, defaulting to `BTC-CHAIN`) to confirm that wallet history
is readable. It returns `{backend, store_id, payment_method_id, ok: true}` on
success, and otherwise propagates the structured error codes (`auth_error`
with `details.missing_permission`, `not_found`, `network_error`) the sync path
uses. `ui.backends.btcpay.test` checks connection health by listing stores.
Both checks can [retry the same GET](backends.md#btcpay-server-greenfield-api)
within the original grant and deadline. Neither saves a result.

### Exchange and Coinos reads

[Exchange setup and sync](exchange-desktop.md#daemon-kinds) and Coinos
account reads can finish out of order. Match replies by `request_id`. The
daemon accepts up to eight simultaneous provider reads and one sync per
wallet. Exceeding either limit returns the retryable
`project_operation_in_progress`. Local status stays available during
provider requests and backoff. Each read has a single terminal response.
A finite JSONL input ending at EOF drains accepted requests. Explicit
shutdown, lock and book replacement cancel outstanding reads. If setup has
already committed, the create response still identifies the saved wallets
and any Coinos `refresh` targets. The cancelled first sync returns
`sync_error.code` of `cancelled` and writes neither history nor a sync receipt.

Live JSONL clients can include `report_progress: true` alongside a nonempty
string `request_id` at the top level. This applies to exchange test, preview,
create and sync and to Coinos test, discovery and create. During a read the
daemon may send `<request kind>.progress` with that ID before the terminal
response. It samples changes at most once per second. The data contains
only `requests` (HTTP attempts started, including retries) and
`wait_seconds` (the current provider pause rounded up, otherwise zero).
Total read time depends on how much history remains and any further
pauses. Clients that omit the flag receive only the terminal response.

`ui.connections.exchange.cancel` is a local operator action. Pass only
`target_request_id`, a nonempty string naming a pending exchange test or
preview or a Coinos test or discovery. A unique match returns
`cancelled: true` and the original read ends with `cancelled`. A missing,
ambiguous or ineligible target returns `cancelled: false`. There is no
standing cancellation for a future request. The desktop uses this on
dismissal and input changes, even during an active freshness run. The assistant and MCP have no access to
these requests.

`ui.connections.coinos.key_guide`, `.test`, `.discover` and `.create` are the
desktop's one Coinos setup (Rust only, never AI tools;
[Coinos desktop setup](coinos.md#desktop-setup)). The daemon recognizes what
the user gave: a read-only token is the coinos.io account sync, a coinos v3
history export the Spending import, a Savings key a descriptor wallet; the
main token is refused locally before any request. `key_guide` and a file
`discover` are local. `test`, a token `discover` (the key check, then one read
of the payment list) and `create` with `sync: true` (the account's first
sync) contact Coinos, each under a consent for that request. `discover`
returns the plan (wallets with free labels, counts, held and Savings rows,
the on-chain and Liquid counterparts no owned wallet observes, prompts) and
writes nothing. `create` checks the inputs and labels, reserves the writer
and commits the local bundle together. A local failure rolls back the
bundle. If the optional first account sync fails after that commit, the
connection stays saved and the result includes `sync_error`.

`ui.connections.bullbitcoin_wallet.create` configures Bull's unified mobile
wallet CSV in one of two modes. The default `wallet_sources` mode accepts
`label`, `source_file`, and optional `networks` (`bitcoin`, `liquid`,
`lightning`) and creates one `bullbitcoin` wallet per selected network, each
sharing the same CSV path with a different `bullbitcoin_wallet_network` filter.
The `existing_wallets` mode accepts `label`, `source_file`, and `routes`
containing `wallet` plus `network`; it stores Bull export routes on those
wallets so their normal descriptor/file source remains authoritative while Bull
metadata enriches matching rows during `ui.wallets.sync`.

`ui.transactions.commercial_context` reads the reviewed or suggested
commercial provenance for one transaction. It joins wallet transactions to
BTCPay payments, their parent invoices, payment-request ids when present,
normalized origin hints such as POS/app/external-order, and linked external
documents. `payment.quoted_rate_exact` is present only for a valid explicit
payment quote. The applied transaction price can have a different source.
`payout_batch` summarises several payouts proven by the same send
(count, summed amount and fiat value), which review together, and
`btcpay_freshness` gives each contributing store's last successful refresh and
`stale` flag. `refund` names the payments an outgoing transaction pays back
(`sales`) or the refunds an incoming one got (`refunds`); with `refund_query`
it also lists up to eight incoming payments a refund may belong to
([customer payments and refunds](tax.md#customer-payments-and-refunds)). The payload is a redacted UI read model; it does not expose raw
BTCPay invoice JSON, rejected matches, payment hashes, destination addresses,
full origin URLs, payment-method configuration, descriptors, xpubs, or API
tokens.

`ui.metadata.bip329.preview` accepts `file`, reads a local BIP329 JSONL label
export, and returns exact/ambiguous/unmatched/preserved counts, duplicate and
conflict counts, and the transaction-tag effects that would be applied. It does
not contact a backend or mutate the database.

`ui.metadata.bip329.import` accepts `file` and optional `apply_ambiguous`, then
imports BIP329 JSONL labels into the active profile. Labels are deduplicated by
record type and reference. Every valid row is stored/preserved; by default only
exact transaction matches are bridged into Kassiber tags through the audited
metadata history path. Ambiguous transaction labels are preserved but skipped
unless the caller explicitly applies them after review.

`ui.metadata.bip329.export` accepts optional `mode` (`stored`, `synthesized`,
or `all`) and optional `wallet`, writes a BIP329 JSONL file under the managed
exports directory, and returns `file` / `filename` for the desktop save-as flow.
Wallet-scoped export includes only records Kassiber can tie deterministically to
that wallet.

`ui.transactions.metadata.update` accepts
`{"transaction":"...","note":"...","tags":["Reviewed"],"excluded":false}` for
the active books/profile. The daemon persists the note, replaces the
transaction tag set (creating missing tag rows), updates the exclusion flag, and
invalidates processed journals so reports are rebuilt before use.

The same grouped save accepts `keep_other`, `review_status`, `taxable`, `at_regime`,
`at_category`, `kind`, `refund_of`, `source`, `reason`, and pricing fields `fiat_currency`,
`fiat_rate`, `fiat_value`, `pricing_source_kind`, `pricing_quality` and
`pricing_external_ref`. Omitted fields preserve authored state; explicit null
clears nullable note/review/tax fields. `refund_of` names the incoming payment
an outgoing refund pays back. Null tags preserve the current set,
while an empty array clears it. Prices must be finite decimals and preserve
their exact scale; missing rate/value is derived from the observed amount.
Exclusion preserves active custody evidence and kind overrides validate the
observed direction. One real save appends one audit event atomically with all
changes and journal invalidation; no-op saves append nothing.

`ui.wallets.update` accepts `{"wallet":"..."}` for the active books/profile and
edits at least one of `label`, the same wallet config fields the create
endpoint takes (`backend`, `chain`, `network`, `descriptor`,
`change_descriptor`, `wallet_material`, `source_file`, `source_format`,
`store_id`, `payment_method_id`, `gap_limit`, `addresses`, `policy_asset`),
`asset_scope` (`bitcoin` or `crypto`, update only; see
[plan 24](../plan/24-crypto-assets.md)), `exchange_platform_binding` (a
platform kind for a `custom` wallet; see
[platform bindings](custody-resolution.md#platform-bindings)), or `clear` — a list of config field
names to remove. `wallet_material`
overwrites the receive/change descriptors when present so users can paste a
fresh export to fix a typo. `ui.wallets.delete` accepts
`{"wallet":"...","confirm":"DELETE","confirm_wallet":"...","cascade":true|false}`.
The desktop uses the unlocked session for these operations. It sends
`expected_scope` (the open workspace and profile IDs) and `expected_wallet_id`.
The latter must equal both `wallet` and the resolved source ID. Deletion also
requires `confirm` and the exact current label in `confirm_wallet`. The desktop
sends these after a single confirmation that names the source and describes
the cascade. These checks guard against acting on the wrong source. They
are not independent authentication.

For compatibility, requests without `expected_wallet_id` still require
`args.auth_response.passphrase_secret` on encrypted databases or a plaintext
acknowledgement (`CHANGE LOCAL DATA` or `DELETE LOCAL DATA`), except for
label-only updates. Wallet export authorization is unchanged.

`{"wallet":"...","deprecated":true|false}` archives or restores the
wallet. Once the wallet has synced, archiving removes it from Refresh all
and background refresh. A forced full sync still includes it (see
[backends](backends.md)). When two wallets claim the same coins, the
non-archived one wins, so `deprecated` is an accounting input. Requesting
the current state again leaves the journal inputs unchanged.

For a store-wide archive or restore the desktop sends each wallet ID with
`expected_exclusive_store: {"backend":"…","store_id":"…"}`. This condition
is valid only for a change to `deprecated` alone. Under the wallet write
lock the core rechecks that this wallet belongs only to that backend and
store. A moved, shared or detached wallet causes a conflict. An individual
wallet action omits this condition and uses the same authentication.

## Desktop invoke contract

`ui.projects.rename` updates the open set’s public catalog name. It takes
`project_id`, `expected_name` and `name`. The open database root must match
exactly one catalog entry with that ID and previous name. The new name
must be unique ignoring case, trimmed and 1–80 characters without control
characters. This desktop-only action returns the updated catalog entry.
It does not open a database, move files, select a set or change credentials.

[Smart Import](smart-import.md) has four native desktop operations.
`ui.wallets.inbox_preview` accepts `paths`, a list of selected files and
folders, and returns numbered `files` and `truncated`. Each file has its base
`name`, which the CLI omits. A refusal with `reason: "limit"` can include
`detail.reason` (`columns`, `rows`, `cells`, `file_mib`, `batch_mib`, `headings_mib`,
`depth` or `line_bytes`) and its numeric `detail.maximum`.
Files eligible for planning or review have
a SHA-256 `digest`. Static file histories return a provider-specific
`history_*` format for inbox planning and application only. They never
offer to save a sync path. The formats `barclays_smart_investor`,
`cgtcalculator`, `interactive_investor` and `jupiter_futures` get
`unsupported` with reason `securities` or `futures` and no digest.
A recognized empty export or one containing only fiat,
cancelled or zero movements gets `status: "skipped"` with reason `empty`
or `no_movements` and no action. A file of the preview can open its own
review or setup without a path:
`ui.documents.import_statement`, `ui.wallets.read_public_export`,
`ui.wallets.create`, `ui.wallets.import_file`, `ui.wallets.import_preview`,
`ui.wallets.ledger_preview`, `ui.metadata.bip329.preview`,
`ui.metadata.bip329.import` and the shell's document staging accept `inbox`
with the preview's `paths` and the file's `index` and `digest` in place of
their file argument. The selection is read again and other bytes are refused
with `import_preview_stale`. BIP329 preview and import parse the verified
bytes directly. Only direct desktop requests resolve `inbox`.

Planning and importing require `expected_scope`, the same `paths` and `files`
containing the reviewed `{index, digest}` pairs, ready or not. Both take
optional `choices`, one object per file: `index` and any of `wallet` (an ID or
`"new"`), `label`, `timezone`, `overlap` (`"import"` or `"skip"`), `rows`
(`"skip"`, for a file with `can_skip`) and `columns`, a
[plan](#matching-a-table) that reads the file as a table.
Without an explicit `columns` choice, planning may reuse a
[confirmed matching](smart-import.md#tables-with-matched-columns). The plan
token binds the resolved mapping. A preview marked `map_columns` can thus
become a planned item. The desktop waits for the plan before opening the
column page for an unfamiliar table.
`ui.wallets.inbox_plan` simulates the imports locally and returns the fresh
scan, a `token` and

- `wallets`: `id`, `label`, `formats` and `format_match` for each wallet an
  import may go to. `formats` are the selected files' formats that already fed
  it.
- `items`: per planned file its `format`, `label`, `wallet_id` (null for a new
  wallet and for orders that only price existing transactions), `new_wallet`
  (false for a file with nothing new, whose label is the wallet that has it),
  `destination` (`matched`, `suggested`, `new` or `chosen`), `save_sync_path`,
  `crypto`, `imported`, `updated`, `skipped`, `left_out` (`{reason, count}`),
  and where they apply `held`, `in_book` with `in_book_wallets` (labels),
  `sync_stopped` and `export_group`. A planned Bisq pair includes its
  resolved `timezone` on both files. The token binds it, and the receipt
  includes it on the trade history.
- `decisions`: per undecided file its `index`, `need`, `detail` (`reason` and
  for a row its number) and where known the `wallets` and `files` involved.
- `review`: the same files as a plain list, and `truncated`.

See [what each answer means](smart-import.md#decisions).
`ui.wallets.inbox_apply` takes the same arguments and also
requires that token, a nonempty `selected` list of unique proposed indices
and `confirm: true`. A refusal carries `details.cause`. The server recomputes the plan and verifies the active
book and input revision under the write lock. It commits all selected
imports together and returns per-file `batch_id` and `wallet_id`, counts, the
[`held_rows`](smart-import.md#what-each-file-adds), journal
status and `undo`, an opaque id or null if nothing changed. The session stays open for subsequent actions.

The apply operation stays local. When online, the desktop follows a changed
import or a decision to count a held import row with a local
`ui.rates.history.status` check. For eligible gaps it calls
`ui.rates.history.fetch` with `kraken` in the same book
([price history](price-history.md)).

`ui.wallets.inbox_undo` takes `undo`, `expected_scope` and `confirm: true`. It
[takes that import back](smart-import.md#undo) in one transaction, runs the
journal step and returns `removed` and `restored` transactions,
`wallets_removed` and `journals`. Undo several newest first. All books
persist the receipt using the book's own encryption setting. Quick Undo
accepts only Smart Import actions from the open session. After reopening,
preview and confirm through `ui.imports.rollback`.
A refusal is `inbox_undo_unavailable` with
`details.cause`: `changed_since` when anything rests on the import, including a
newer one still in the book, or `expired` when this process does not know the
id (already undone, or the book was locked or reopened).
For a changed book, `details.blocker` can identify a newer import
(`newer_import`), a price edit (`price_edit`) or another transaction edit
(`transaction_edit`). A local edit refusal can include the affected
`transaction_id`. The AI and MCP projections omit that navigation target.
None of these inbox operations is a chat or MCP tool.

`ui.imports.list` accepts `history: true` without a wallet for the active
book's whole imports, including reversals. The `history` array is newest
first. Page with `limit` and the last ID as `before`. The desktop alone gets
`sources`, up to three live batches with a wallet label, filename without
directories and first and last row timestamps. Undo removes these details
with the batches and leaves the daemon session open. A run can also have
a `whole_import` reference. Supply that `whole:` ID as `batch` to
`ui.imports.rollback` for the whole action. Preview with `dry_run: true`,
then confirm with the active scope, `confirm: "DELETE"` and the returned
`plan_digest`. The preview includes `runs`, `transactions_to_delete`,
`restored`, `wallets_removed` and `import_originals_removed`. For both
whole-import rollback and quick Undo, `restored` includes transactions
that count again. When a reversal withdraws answers about held rows,
`also_removed.review_answers` gives the number of affected rows. The
writer rechecks the book and its dependencies before changing anything.

An edit that includes or excludes a row
[held by an import](smart-import.md#rows-the-book-already-has) can change a
second transaction. The answer names it: `set_aside` or `counts_again`. If the
row could repeat several, the edit is refused with `held_row_unclear` and
`details.transactions`. `keep_other: true` with `excluded: false` says that both
are real and leaves the second one counting, or brings it back.

`ui.reports.private_origins` requires `expected_scope` with the open workspace
and profile IDs. The daemon checks the scope again in the report's SQLite
snapshot. The only other argument is an optional `review` object following the
[private origins format](private-origins.md#review-a-snapshot). It takes no
paths, selectors or caller-provided inventory. This sensitive read returns
outpoints, wallet IDs, integer msat strings and review categories. It performs
no sync or journal maintenance. The desktop never caches or retries it.

The local [Bitcoin account group](desktop.md#bitcoin-account-groups) kinds
use the active book. `ui.wallets.groups.list` returns the groups, their members,
observed integer `balance_msat` or null, `overlap` and `stale` flags, and a
`version` for each group. Pass that version, the `group` ID and a zero-based
`page` to `ui.wallets.groups.activity`. The desktop sends `expected_scope`.
The read groups local BTC observations by native txid before paging, with
25 entries per page. Each account keeps its wallet ID and observation count.
A single observation has a row ID. Repeats have a null `id` and `delta_msat`.
For transactions with at most 25 observations across all accounts, the desktop
also gets each repeated account's `records` with local ID, time and individual
`delta_msat`. These records are omitted from AI and MCP results. Ambiguous
movement returns a null aggregate. Reload the list after membership or input changes.
`ui.wallets.groups.options` accepts a `group` ID for edits. Omit it for creation.
The response field `activates_group_schema` is true when saving would
create the optional membership table for the entire project database.
Show the compatibility warning before saving. The revision covers this
flag, which is not a request argument. MCP checks the pinned book's
options before allowing a write. It refuses to enable the project-wide
table and requires a fresh revision after the user enables it in Kassiber.
In chat, every group change requires individual approval in every permission
mode. Wait for `ai.chat.tool_consent_required` before prompting. It includes
the summary of the change and sets `can_allow_session` to false.
Both `ui.wallets.groups.save` and `ui.wallets.groups.dissolve` require
`expected_scope`, the options' `revision` and its `input_version` as
`expected_input_version`. Save replaces the complete `members` list of wallet
IDs and the `label`. Dissolve requires an existing group. The writer checks
the selection, identities, active book and version again under the write lock.
The group ID never serves as a wallet ID.

`ui.wallets.addresses` is a local read for the desktop's **Addresses** tab.
It requires `expected_scope`, the exact `wallet` id, `branch` (0 receive or
1 change), a non-hardened starting `index`, positive `count` and boolean
`export`. A page allows up to 100 rows and stops at index 2147483647.
An export allows up to 1,000 rows and rejects a range that crosses that
boundary. Both return the wallet id, network, branch, starting index,
observer epoch, tip height and rows of addresses with local output counts
and satoshi balances. The read checks the bound network, paired public
descriptors and fresh BDK checkpoint. It rechecks the expected book in
the same database snapshot as the observer. It takes no file path, performs no
sync and exposes no descriptor or configuration. The desktop writes the
CSV after the user chooses a new file.

The [Assistant](ai.md#agent-access) and [MCP](mcp.md) can request a separate
projection with full agent access. The executor checks the original project
and book and takes only `wallet`, `branch`, `index` and `count` (1–20).
It fixes `export` to false and returns the wallet, network, branch, starting
index, tip height and rows with index, address, output count, unspent coin
count and integer `balance_msat`. The observer epoch stays local.

`ui.wallets.labels` is a desktop-only, admin-class read of the address and
coin labels stored by `ui.metadata.bip329.import`. It requires
`expected_scope` and exactly one other field:

- `refs`: 1 to 1,000 addresses or `txid:vout` outpoints. The result's `labels`
  holds `ref` and `label` for each one that has a label. Nothing is derived.
- `query`: up to 160 bytes of text. `matches` holds up to eight labels that
  contain every word, newest first, each with `ref`, `label`, the owning
  `wallet`, the address `index` if `ui.wallets.addresses` lists the address
  there today and, for a coin, the local `transaction` row that created it. Labels of addresses no wallet of the book
  owns are left out. Ownership comes from the same local index as
  `ui.wallets.identify`.

Labels are returned on one line of up to 200 characters without control or
text-direction characters. The read contacts no server and writes nothing. It
is not an AI or MCP tool, and the desktop keeps the reply out of its shared cache.

`ui.reports.preview_layout` is a scoped, read-only desktop request. It
takes a report kind, its typed export options and a one-based page number.
The source-of-funds variant requires the current review fingerprint.
The single-page `transaction_confirmation` variant requires page 1 and
`workspace_id`, `profile_id`, `transaction_id` and `language` in
`options`. The optional `amounts` field accepts `original` (default),
`both` or `eur`. The service resolves the selected entry in the active book and
returns `eur_available` based on its stored EUR valuation.
Only this variant returns `pdf_hex` (up to 2 MiB decoded) alongside
`language`, `pages` and the single SVG in `sheets`. The desktop can save
these same bytes after the user picks a new file.

The assistant's consent-gated report export uses this renderer internally
with the turn's workspace and profile. It saves the confirmation under the
managed reports directory and returns only artifact metadata. The internal
export target has no public JSONL route.

The table variants `full_xlsx`, `full_csv`, `austrian_e1kv_xlsx`,
`austrian_e1kv_csv`, `wealth_xlsx`, `wealth_csv` and `year_handoff` require
page 1. They return `report`, `draft` and `table_hex` (an XLSX workbook or a
ZIP of CSV tables, up to 4 MiB decoded). The service prepares the tables
under a read snapshot without publishing files, registering a completed
export or creating a check code. The Austrian CSV folder is zipped in
memory for preview only.

Other PDF replies contain document language, draft and provisional flags, the reasons
for provisional figures (`period_open` and `incomplete_coverage`), missing
rate status, page count and generated
page drawings (up to five pages within a 4 MiB drawing budget, otherwise
only the requested page). The count includes the comparison page with
static preview artwork. Rendering it issues no code and starts no prover.
No preview request can supply a document, template
or file path. It creates no managed export and grants no disclosure. The assistant
has no preview tool.

The wealth and exit-tax PDF export replies include a `missing_rates`
boolean derived from the report used to write the file. The desktop
uses that value for the confirmation even if the earlier preview
used different market data.

The desktop requests `ui.loans.list` with `overview: true` and a required
`expected_scope` for the Transactions page. The store verifies that scope
again in the read snapshot. It reads transaction IDs and roles (`marks`, with
`has_interest: true` only for payments containing interest) and reconciled
BTC collateral (`groups`) in one snapshot. Groups carry a local display name,
first date, payment count, exact `remaining_msat` string (null for invalid
histories), status (`open`, `returned`, `review`) and the transaction to open.
The chronological `history` identifies each `transaction` and its `kind`
(`initial`, `topup` or `return`). The review target can differ from the
first payment.
The default list for the detail panel, review and AI omits groups and names.

`ui.loans.mark` accepts `as: "principal-repaid"` and optionally `interest_msat`,
an unsigned integer string excluding the network fee. Omission means principal
only. The desktop also supplies `expected_payment_msat` with the split. The writer
rejects a changed payment before saving. For the entire payment as interest, use `as: "interest-paid"` without
an amount. The mark and default list return `interest_msat` and `principal_msat`
as exact strings on payments with interest. Full interest uses the role
`loan_interest_paid`, partial interest keeps `loan_principal_repaid`.

`ui.loans.review` reads one local BTC transaction by internal `transaction` id.
It returns available choices with exact msat strings and a `plan_digest` per
choice. The desktop sends `expected_scope` with both the review and the confirmed
`ui.loans.apply`. Apply rebuilds the choices under the writer lock, checks the
digest against the book, journal input version, transaction and proposed effect,
then marks and links atomically. A stale selection requires a new review.
A booked payment has `history`, `remaining_msat` and reviewed `changes`
instead of new booking choices. Invalid histories have a null balance.
An excluded payment retains read-only history with no edit digests.
`without_msat` and `without_review` describe
the previous group after removal. Each destination supplies its own balance
and report hold. Apply accepts an optional `name` for a new pledge or a name
edit. An empty name clears the label. Names are local to the book, single
line, up to 80 characters and independent of mark notes. They are never
used for matching. Generic mark and link requests cannot move assigned
collateral to another loan. Unmark refuses to leave a return unfunded.

For a booked group with `can_correct`, the desktop passes `correction` to
`ui.loans.review`. An empty object opens the editor. Each changed payment ID
maps to `"new"` (one shared new pledge), `"remove"` or
`{"existing":"<first posting transaction ID>"}`. Unlisted payments stay
with their original loan. Only whole payments from the selected BTC group
can move. The result includes `history`, `destinations` and `effects`.
Each effect shows total collateral posted before and after the edit, the
previous and proposed outstanding balances, any report hold and
the first shortfall with its transaction, date and missing msat.
Only a nonempty proposal with all returns funded chronologically gets a
`plan_digest`. Send the same correction and digest to `ui.loans.apply`.
Both calls require `expected_scope`. Apply checks the active book and
rebuilds the proposal under the writer lock, keeping notes on reassigned
payments. A failed operation rolls back all edits, including invalidations.

For a new desktop-invoked kind, keep these declarations in lockstep:

| Layer | Declaration | Source |
| --- | --- | --- |
| Daemon handler support | `supported_kinds()` | [crates/daemon/src/lib.rs](../../crates/daemon/src/lib.rs) |
| Desktop app invocation | `ALLOWED_DAEMON_KINDS`, `STREAMING_DAEMON_KINDS`, `AI_RUNTIME_KINDS` | [kinds.rs](../../crates/kassiber-desktop/src/kinds.rs) |

The desktop app's lists must be a subset of daemon support. A kind missing
from them fails as `kind_not_allowed` before the request leaves the app.
[desktop_boundaries.rs](../../crates/daemon/tests/desktop_boundaries.rs)
checks the lists against the daemon; the app's own `kinds` tests check every
kind its code sends.

These are privilege boundaries. AI runtime kinds have their own
`AI_RUNTIME_KINDS` gate. AI-only reads and unsolicited worker events are
intentionally absent from renderer invocation; confirm a real desktop caller
before adding a kind. Do not add generic shell/filesystem dispatch or
`reveal-*` kinds to the ordinary desktop invoke path. Ordinary reads must redact
stored wallet material and credentials. Explicit setup requests can carry
locally entered wallet material; that does not authorize later disclosure.

### Matching a table

`ui.wallets.table_match` (Rust only, a read) shows how any table reads as ledger
rows ([rules](imports.md#matching-the-columns-of-any-table)). It writes nothing.

- **File:** `source_file`, `filename` with `source_bytes_base64`, or `inbox` with
  a Smart Import preview's `paths`, `index` and `digest`. A request line holds
  1,000,000 characters, so a file over about 700 KB needs `source_file`.
- **`plan`** (optional): `sheet`, `header_row` (1-based, 0 for none), `columns`
  (`[{index, field, unit?}]`, 0-based), `kinds` (row label to ledger Type or
  `skip`), `statuses` (status text to `final` or `skip`), `date_order`,
  `decimal`, `timezone`, `no_type`,
  `amount_includes_fee`. What is absent is suggested.
- A numeric edit uses `corrections: {digest, cells: [{row, column, value}]}`.
  Give the original file digest, one-based record number, zero-based column
  and decimal string without grouping. At most 256 distinct cells are
  accepted. The edits belong to this run only.
- If the inbox marks a provider file `can_repair`, start with
  `{"repair":"<digest>"}` and add only `corrections`. The preview shows the
  affected row with up to two neighbors on either side. The same provider
  must accept the complete result before it can enter an inbox plan.
- **`limit`** (optional): sample rows, 50 by default, at most 200.

The answer has `file`, `header_row`, `digest`, the effective `plan`,
`remembered`, `kind_options`, `columns`, `rows`, `booked`, `questions`, `counts` and, while a
required column is missing or ambiguous, `blocked`. For `amount_choice`,
`asset_choice` or `fee_choice`, the competing columns carry `candidate: true`.
Assign one the corresponding field before planning. The fee column must
cover the complete charge. A question names its `column`
where one is meant. The answer to `unit` and `currency` is that column's `unit`;
`fee_included` takes the options `false` and `true`. For a `label` question
whose options are `final` and `skip`, place the answer in `statuses`. Other
label answers belong in `kinds`, even if both questions have the same value.
`kind_options` lists the ledger types and `skip` for editing remembered type
labels. Open questions can narrow these choices by direction. The core
checks each row again after an edit.

To import it, send the plan as `columns` in the file's choice to
`ui.wallets.inbox_plan` and `ui.wallets.inbox_apply`. The answer's `digest` is
the one `files` binds, also for a file whose preview had none. The `token`
binds the plan. `ui.wallets.import_file` refuses a `plan`. The kind is no chat
or MCP tool.

### Extension pages

`ui.extensions.inspect` accepts `module_base64` and returns the validated
manifest, SHA-256 and trust warning without running the module. The native
desktop displays typed record actions and actions with a declared [page](extensions.md#native-desktop-pages).
`ui.extensions.run` requires the same module bytes, `sha256`, `action` and
exactly the declared input. Omit `input_base64` for `none`. For `file`,
encode either the chosen file or the JSON form answers. Other fields,
including paths and wallet or journal grants, are refused. The reply contains
only bounded `positions` and `tables`.

`ui.extensions.preview` and `ui.extensions.apply` use the same pinned module
and action plus the native picker’s `state` path, `history_mode` (`open` or
`create`), `passphrase_secret` and,
when applicable, `input_base64` and the exact `grant`. Only typed histories
are accepted. Apply also requires `approval`. The shared record host checks
the requested existence state on the same read as the previous ciphertext,
then verifies the command, projection, destination and worker result.
It returns the exact proposed record separately from the untrusted tables.
No file path, passphrase or ciphertext goes to the guest.

The management kinds accept the native history path and passphrase. Omit
`approval` to preview. A write requires the exact digest for that review.

* `ui.extensions.share` accepts `record_key`, `document` (invoice or sale)
  and `destination`. An approved invoice also needs `confirmation`, a path to
  separately confirmed payment terms.
* `ui.extensions.recover` accepts `destination` for the whole plaintext JSON.
  Only the schema, counts, digest and identifying metadata enter the review.
* `ui.extensions.erase` accepts `record_key`. If the affected records exceed
  256 KiB, the preview replaces the list with `affected_counts` by action and
  `affected_sha256` over the complete list. Approval still binds every record.
  The success reply omits erased fields.
* `ui.extensions.upgrade` accepts the candidate `module_base64`, `sha256`
  and a fresh `destination`. The first preview returns `access`. Resubmit it
  for the copy summary and retain it alongside `approval` for the final write.

The first three kinds reject module bytes. Management replies are limited
to 512 KiB. All eight operations run before lazy book opening. They have no book scope, no
automatic retries and no AI or MCP exposure. The desktop holds a ticket for
each operation and excludes their replies from the shared read cache.

Only a final write with an approval uses the desktop's retained
`settings.extensions.write` ticket. It can finish across a screen close,
lock or book switch. If the initiating screen is gone, the desktop records
only the outcome alongside the original operation and path. A lost connection
leaves the result unknown. Preview tickets still expire with the screen.

If publication succeeds but the directory flush fails, the daemon returns
the non-retryable error code `extension_durability_uncertain`. The file was
already created or replaced. Clients must discard the approval and direct
the user to inspect the original destination before retrying.

## Request routing

Requests carry a caller-chosen `request_id`, a `kind`, and optional `args`:

```json
{"request_id":"status-1","kind":"status"}
```

Responses use the normal machine envelope plus the same `request_id`.
The supervisor resolves only the matching request's exact-kind terminal record,
`error` or `auth_required`; a streaming kind's intermediate records reach the
same request as progress.
`schema_version` follows the CLI machine-output contract; bump it only when
consumers must change how they parse daemon envelopes.

```json
{"kind":"status","schema_version":1,"data":{"database_encrypted":true},"request_id":"status-1"}
```

Any request may carry `args.expected_scope` (`{workspace_id, profile_id}`):
before the kind's handler runs, the daemon compares it with the open book
and refuses a mismatch with `stale_context`, so nothing in that request
reaches a handler, a provider or a tool. Desktop dialogs that span an
asynchronous step use it, and every desktop `ai.chat` turn carries the book
it was asked in (see [AI](ai.md)). The exchange and Coinos handlers
retain the checked book context. They check it again when preparing a
read, under the write lock when saving a connection and before publishing
a sync. A change of active book during a request cannot redirect the save.

Successful `ui.wallets.import_file` and `ui.wallets.import_samourai`
requests normally end the desktop daemon session.
If an exchange read is pending, the session stays open. The file receives
its own receipt immediately after import. A sync checks the current book
again when it publishes, including any rows just imported. Lock, shutdown,
offline mode and a book switch still interrupt outstanding reads.

`status.data.database_encrypted` reflects the live database file, so desktop
views should prefer it over persisted UI identity when deciding whether a
local-auth action needs a passphrase or a plaintext acknowledgement.

While the database is locked, any book-bound request (`status` included) is
answered with the database's own challenge, which names the data root the
passphrase would open:

```json
{"kind":"auth_required","schema_version":1,"data":{"scope":"unlock_database","label":"Enter the SQLCipher database passphrase to unlock Kassiber.","data_root":"/path/to/data"},"request_id":"status-1"}
```

`status.data.data_root` and this `data_root` are the daemon's word for which
book it serves; the desktop keys its Touch ID Keychain item by it rather than
inferring the book from its launch arguments or the project catalog.

`status` with `args.storage: true` adds `storage: {database_bytes, wal_bytes}`,
the on-disk size of the open book's database file and its write-ahead log
(`null` when a file is absent). It stats local files only and is opt-in, so
the default `status` payload is unchanged;
the AI `status` read never includes it. Settings → Data & storage asks for it.
The CLI `status` does not offer it yet: a flag would change the
`status` and `commands describe` output, which needs a golden update first.

`status` with `args.revision: true` adds `revision`, an opaque token for the
open book's committed state: it changes whenever a write commits through the
daemon's connection or another one (a background sync, watch, or graph
worker), and never repeats across a reopen or a daemon restart. `null` means
the store cannot tell. It is opt-in for the same reason as `storage`. `status` stays answerable
while a refresh runs, so the desktop reads the token before and after a
refresh's reads and repeats the reads when it moved (see
[desktop loading and freshness](desktop.md#loading-and-freshness)). Compare
tokens only for equality; their shape is not a contract.

`ui.network.offline` returns `{offline, environment_blocked}`, and
`ui.network.offline.set` takes `{enabled: bool}` and returns the same shape.
Both answer without opening or unlocking a book: the switch is the
machine-wide [offline mode](privacy-and-security.md#offline-mode) preference
that every CLI process also reads. `offline` is the switch alone.
`environment_blocked` reports `KASSIBER_NO_EGRESS`, which the switch cannot
lift and which covers fewer paths, so callers keep the switch usable while it
is set.

Errors use the standard error envelope shape and also echo `request_id` when
the request supplied one. Malformed JSON and non-object requests cannot carry
a caller request id, so they return `request_id: null`. `daemon.shutdown`
asks the daemon to write a final shutdown envelope and exit cleanly.

Unsolicited daemon→UI events (records with no originating request, e.g. the
background freshness worker's `ui.freshness.progress`,
`ui.freshness.background`, and `ui.freshness.worker` records) use a dedicated
event envelope class: a top-level `event: true` marker and never a
`request_id`. They are built with `build_event_envelope` in
[`crates/envelope`](../../crates/envelope/src/lib.rs).

```json
{"kind":"ui.freshness.background","schema_version":1,"data":{},"event":true}
```

The desktop's supervisor hands event records to the app as events instead of
routing them by `request_id`. Apart from the startup `daemon.ready` handshake,
any other post-ready record without a `request_id` — including an event record
that wrongly carries one — is a fatal supervisor protocol error that marks the
daemon broken.

`status`, the `ui.*` snapshots, report export kinds, `ui.wallets.sync`,
`ui.freshness.*`, and `ui.journals.process` are backed by real data today.
A backend with the program `kassiber-proof` beside it answers `proof: true` in
`ui.report.blockers`. Ordinary saves create comparison codes only. Pass
`{"proof":true}` to `ui.reports.export_pdf`, `ui.reports.export_xlsx`,
`ui.reports.export_csv`, `ui.reports.export_austrian_e1kv_pdf` or the
source-of-funds PDF export to add a
[Kassiber Proof](kassiber-proof.md) to that save. A tax proof covers the
unfiltered book, that of an E 1kv its one year. The response names the carrier in `verify_qr.proof` as `pdf`
or `png`. Keep the option out of previews. Such a save runs on a worker with a
connection of its own, so its reply can come after those of later requests.
Only one runs at a time (`proof_busy`). Lock, a project switch and shutdown
stop it (`proof_stopped`) and leave no file. An export the assistant makes runs
on the same worker, and stopping the chat stops it too.
The private request never appears in the response.

Report export kinds write files under the active project's managed
`exports/reports/` directory and return the written path plus metadata,
including `verify_qr`, the outcome of the
[check code](report-design.md#check-codes) saved beside it. The transaction
confirmation preview makes no code. It returns `verify_labels`, the code's
plain labels, and the desktop makes the code when it saves those PDF bytes. UI
kinds not yet wired return `daemon_unavailable` instead.

`ui.overview.snapshot` remains scoped to the active book/profile.
`ui.workspace.health` is also active-context health despite the historical
workspace name; use `ui.workspace.overview.snapshot` for whole book-set reads.
`ui.workspace.overview.snapshot` is the book-set overview read model. It
requires `args.workspace_id`, does not switch the active book, and returns an
operational rollup across all profiles in that workspace: connection tiles,
recent transactions/activity, BTC balance series, portfolio series, fiat rows,
journal freshness, quarantines, and report readiness. Every aggregate also
keeps `profileId`/book labels or a `books[]` boundary so journal and report
warnings point back to the exact book. The payload must never merge tax lots,
transfer semantics, or journal state across books; cross-book values are
treasury/readiness summaries only. If all books share one fiat currency, fiat
totals use the same latest-rate semantics as each book overview. Mixed fiat
sets return BTC-native totals plus per-book fiat rows and mark the fiat rollup
as `mode="mixed"` / `partial=true` instead of converting between currencies.
Desktop drilldowns from the book-set overview are book-scoped routes; they
must make the active-book switch visible before navigating.

Both overviews carry `fiat.completeness`, because `eurCostBasis`,
`eurUnrealized`, `eurRealizedYTD`, and the portfolio series' `costBasisEur`
come from journal entries while the displayed BTC balance comes from observed
coins. Quarantined rows and everything after an unresolved custody gap have no
journal entries, so the basis can be off in either direction. The block is:
`state` (`complete`, `incomplete`, `stale`, or `unavailable`),
`costBasisComplete`, `reasons` (a subset of `journals_stale`, `quarantines`,
`custody_unresolved`, `missing_prices`, `market_rate_missing`),
`quarantineCount`, `quarantinedInboundMsat` and `quarantinedOutboundMsat`
(amount plus fee for outbound rows), `basisCoveredMsat` (BTC carrying journal
basis, from processed wallet holdings or the journal-entry net), and
`basisUncoveredMsat` (displayed balance minus covered, never negative). It also
has `earliestIncompleteAt`, the first quarantined, custody-blocked, or unpriced
instant, plus `missingPriceCount` and `marketRateMissing`. Stale journals
report `null` coverage and `null` start, which means every point is affected.

With current journals and only pending on-chain confirmations,
`bookedBasisOnly: true` permits displaying the booked subset with a label.
`eurCostBasis` and `eurRealizedYTD` still come from journal entries.
`eurUnrealized` uses `basisCoveredMsat` at the book rate less that basis.
`eurBalance` still values the observed balance. Missing prices on those
pending rows do not count as missing booked prices. A rollup carries this
flag only when each incomplete book qualifies. A missing market rate still
prevents showing market gains. Report readiness and quarantine counts stay
unchanged.

When `costBasisComplete` is false, basis, unrealized, and realized figures must
not be presented as exact. Series points at or after `earliestIncompleteAt`
share that limit; earlier points stay valid. `eurBalance` keeps its
best-available valuation (latest transaction rate, else 0) for compatibility,
so readers treat it as unavailable when `marketRateMissing` is true. Custody
and missing-price reasons reuse the report-blocker helpers. Each book-set fiat
row and the rollup carry the same block, with the rollup taking the worst book.
Book rows in `books[]` also carry `balanceSummary` and `taxFreeBalance`, and
book-set BTC totals use each book's de-duplicated `balanceSummary.totalBtc`.
The desktop normalizer maps a missing or unknown block to `state="unavailable"`
with `costBasisComplete=false`, so it never reads as complete.

A book holding crypto assets other than Bitcoin also has `otherAssets`, one
row per asset ([plan 24](../plan/24-crypto-assets.md)), never counted in the
Bitcoin figures above. `quantity`, `quantityUnits` and `walletCount` come from
the canonical quantity balances of current journals (`source: "books"`),
priced or not, else from transactions (`source: "transactions"`). `costBasis`
is what journals booked for the asset, `basisQuantity` how much of the
quantity that covers, and `basisComplete` whether it covers all of it.
`marketValue` is `null` without a price in the book, and `unrealized` is
`null` unless both the price and a complete basis are known.

## Freshness jobs

Kassiber's daemon owns source freshness. The desktop configures, observes,
retries, pauses, resumes, and cancels jobs, but it never performs network sync
itself. Persistent state lives in SQLite under `freshness_jobs` and
`freshness_source_states`.

The daemon serves the supported Bitcoin variants of
`ui.wallets.sync`, `ui.freshness.run` and `ui.workspace.freshness.run`, including
their default local journal refresh. Successful executions require a
nonempty UTF-8 string request ID and a fully supported source selection. An unsupported source, wallet or backend shape
refuses before consent.

The request runner owns a separate connection, streams product progress,
services `ui.freshness.cancel`, `.pause`, `.resume` and offline changes while
fetching, and joins before book switching, locking or shutdown. Private
successful-job graph grants enter a bounded mailbox only after the terminal
record is written and flushed. Automatic graph lookup then uses the captured
backend through `kassiber-net`, its own SQLite/SQLCipher connection and the same
source controls. Saved jobs, launch, status and idle without a live request
grant cannot authorize graph work. See the
[Rust product checkpoint](rust-shell.md#bitcoin-wallet-sync-product-routes-r5-no-refresh).

Within the daemon, refresh execution is serialized across recovery, queueing,
batch fetch and apply. A background tick skips an occupied execution slot; an
explicit competing refresh returns retryable `project_operation_in_progress`,
unless the running one is a [live update](#freshness-jobs), which ends for it.
While [offline mode](privacy-and-security.md#offline-mode) is on, the
background tick returns before reading the book and resumes once it is off.
The local-evidence watch worker likewise skips authorized acquisition while it
is on and keeps evaluating local watches.
Report-read sync preserves its opt-out/no-op behavior, and reports contention
through its existing failed maintenance result. Cancellation controls remain
available while a refresh owns the slot. Exact selected jobs completed by
another executor are returned within the requested limit; running jobs are
never represented as completed.

Job types are separate so partial success stays usable:

- `onchain_wallet_history` for descriptor/address wallet history through
  Esplora, Electrum, or Bitcoin Core.
- `btcpay_wallet_source` for BTCPay confirmed wallet-history imports and
  payment ledgers. Both refresh the store's provenance first; payment ledgers
  fail when it cannot be read.
- `btcpay_provenance` for BTCPay comment/label enrichment on mapped wallets and
  invoice/payout provenance for mapped and provenance-only stores.
- `market_rate_coverage` for incremental missing-minute rate coverage.
- `journal_refresh` for follow-up local journal processing.
- `wallet_graph_references` for bounded background graph-cache completion after
  successful wallet sync, scoped to that wallet's selected backend.

Market-rate jobs first seed the bundled Kraken BTC hourly BTC-EUR/BTC-USD
archive into `rates_cache` when missing, then fetch a small latest quote from
the configured live market-rate provider for current BTC price display.
Coinbase Exchange is the default provider when none is configured; CoinGecko is
also supported for live latest-price refresh. When the configured provider is
Coinbase Exchange, the job also performs the existing live incremental
minute-coverage pass for exact transaction timestamps. Live provider refresh is
gated on the `market_rates` source class: the foreground and background enqueue
paths skip the market-rate source when it is disabled, and the job handler
itself also refuses any live provider call (returning `live_refresh: false`,
`skipped_reason: market_rates_disabled`) so a profile with market-rate refresh
off never reaches Coinbase Exchange, CoinGecko, or mempool — only the offline
bundled seed runs. Background jobs skip the manual 30-day warm-cache fallback
when no transaction minute is missing, so hourly price refresh stays
provider-light. The bundled offline Kraken hourly seed includes a daily-derived
pre-Kraken backfill from the existing Coin Metrics + ECB-derived daily bundle,
so cached BTC-EUR/BTC-USD coverage starts at `2011-01-01` without adding
another live provider. Kraken CSV remains an offline archive/import path
because it needs a local file or bundled archive.

Source states are `fresh`, `queued`, `syncing`, `paused`, `rate_limited`,
`partially_stale`, `failed`, and `blocking_reports`. Report reads are blocked
only when source staleness, missing rates, or journal readiness makes the
report unsafe. Rate limits are normal state: a 429/`Retry-After` cools down the
affected source/provider only, while other queued jobs can continue. The
`blocking_reports` flag, not the cooldown label alone, decides whether reports
must wait. Final accounting exports enforce that persisted flag in both the
desktop daemon and CLI, and also wait while a configured Silent Payments
wallet's scan is pending or incomplete (the `silent_payment_scan_*` report
blockers): before its first scan such a wallet has no freshness row to flag. Read-only previews, raw transaction exports, and audit
packages remain available so a failed source can still be investigated and
repaired without producing a misleading final report.

`ui.freshness.status` returns the active profile policy, source states, active
jobs, and summary counts. `ui.freshness.configure` writes the general freshness
policy (`background_enabled`, `report_read_sync`, and per-source-class opt-ins).
The legacy `auto_sync_before_report_reads` argument remains accepted and maps
onto `report_read_sync` plus wallet-source opt-ins. `ui.freshness.run` enqueues
and optionally drains due jobs. `ui.wallets.sync` now delegates to that same
daemon-owned queue with `rates=false`; when a wallet is supplied it is
source-scoped to that wallet, while a book/global refresh can enqueue the
remaining wallet, rate, and journal jobs without duplicating the already queued
source.

The desktop uses `ui.wallets.sync_checked` for **Sync Current Wallet**,
Refresh and Full rescan on non-exchange wallet pages, and the Spending and
Savings refreshes after [Coinos setup](coinos.md#desktop-setup). Exchange API wallets
use `ui.connections.exchange.sync` instead. The desktop supplies the active
book scope when known, but that path has no `expected_wallet_id` check.

The daemon advertises `ui.wallets.sync_checked` in
`daemon.ready`. It requires `expected_scope`, `wallet`, `expected_wallet_id`
and an explicit `process_journals` boolean. The menu sends `false`. Refresh
and Full rescan on the page send `true` for the usual local journal step.
Coinos follow-ups also send `true` and use the ID from the save reply for
both `wallet` and `expected_wallet_id`.
The plan must select that single ID. A reassigned name or a name matching
another wallet's ID returns `stale_context` before queueing work or contacting a backend.
The worker revalidates the selection before execution. The desktop never
falls back to a label-only request if a different daemon starts.

`ui.freshness.cancel`, `ui.freshness.pause`, and `ui.freshness.resume`
mutate the job/source state. `ui.freshness.cancel` also accepts
`target_request_id` to cancel an active or queued freshness request (including
prefetch and direct-sync stages before a queue `job_id` exists), and when both
`target_request_id` and `job_id` are passed it cancels the active worker token
and best-effort marks the queued job row cancelled.
Their entire response, including `result`, uses the shared freshness UI
projection. Private source checkpoints stay in SQLite and are omitted from
cancel, pause, and resume results as well as status snapshots.

`ui.wallets.live_updates` (admin, desktop only, requires `expected_scope`)
serves the desktop's **Live updates** switches. Without arguments it lists
locally which wallets of the book can have them, as rows of `wallet`,
`binding`, `backend` and `state` (`off`, `connecting` or `live`): Bitcoin
descriptor wallets that synced before, are not paused, have no second source
and use an Electrum server marked as operated by the user. The opaque
`binding` covers the wallet's keys, its server and its route. With `on`, an
object of wallet and binding, the daemon's connections cover exactly the rows
that still match, so `"on": {}` ends them all. It holds one connection per
server. Lock, a book switch, a restore and offline mode end it. After every
other request that is not a read the daemon compares its connections with the
rows again and ends those whose binding is gone, for example because the
default server changed. The desktop then names its wallets again.

A `ui.wallets.live_updates.changed` event carries `wallets` and `state`.
`live` means a sync is due, because the server reports a change or the
connection just opened. `connecting` means the connection is gone; after an
attempt that failed, `message` says why. On `live` the desktop sends
`ui.wallets.sync_checked` with the wallet's `live_binding` and
`process_journals: false`. The daemon refuses a binding that no longer matches
with `stale_context`, uses a narrowly scoped grant for that one source and
follows up with no graph lookup. A notice is never wallet data: the sync
verifies everything.

Nobody waits for such a sync, so it stays out of the way. Reads are answered
beside it. Any other request ends it first, and the desktop asks again later.
Until it succeeds it does not touch the source's freshness state: cancelled,
failed or left behind by a daemon that stopped, it leaves the book as it was,
and reports stay as ready as before. Its job row records the outcome. Jobs
that a stopped daemon left behind for other wallets wait for the user's next
sync. A sync the user starts takes its place and reports failures as always.

Every user-triggered `ui.wallets.sync` or `ui.wallets.sync_checked`
(unless `process_journals: false`),
`ui.wallets.import_file`, `ui.wallets.inbox_apply`, `ui.wallets.inbox_undo`,
`ui.wallets.document_import.import`,
`ui.wallets.import_samourai` and confirmed BTCPay Bark conversion finishes
with the local journal step. This runs exact
automatic transfer pairing followed by a rebuild, recorded as the book's
journal freshness job. Stored MOVE decisions and ownership review cards block
conflicting automatic pairs only against a current projection, so a stale book
is rebuilt before pairing and rebuilt once more only when pairs were applied;
a current book that gained no pairs is left as is. The first stale rebuild
commits separately. If the second rebuild fails or is cancelled, that first
rebuild remains; pending pairs, their candidate cache and the second rebuild
roll back together. The step performs no network
I/O and honors the policy's `journals` source class. Its outcome is returned as
`journals: {status, rebuilt, quarantines, auto_pair_applied, error}` with
`status` one of `processed`, `current`, `deferred`, `disabled`, `failed`,
`cancelled`, or `skipped`; a failed or deferred step never turns the finished
sync or import into an error. After a successful import, the desktop
offers a journal retry for a failed or cancelled step. Retrying leaves the
imported wallet and its transactions in place. A later `processed` or
`current` result clears that retry, even after a different import. If the
result reports skipped automatic pairing, the desktop shows a warning and
keeps any pending retry that includes pairing. A background rebuild that
doesn't request pairing also leaves that retry available.
`ui.freshness.run` returns the same summary when
journals were requested, including `disabled` when the policy skips them.
`ui.journals.process` runs the same step (always rebuilding). The optional
argument `auto_pair: false` skips automatic pairing. Desktop maintenance also
sets `automatic: true`, which requires pairing off. The worker checks that
journals are enabled, unpaused and free of competing jobs at admission and
again inside the write transaction. In automatic mode, any writes from
input repair or cached pricing roll back the transaction with
`journal_input_changes_required`. Retry from a failure notification preserves
the original automatic mode and pairing choice. Explicit rebuilds remain available.
The Review screen passes `auto_pair: false` after the owner's own decisions, so a recalculation never pairs
what the owner did not choose. A run without automatic pairing, and a run
whose automatic pairing paired something, recount the open transfer
candidates for `ui.review.badges` on the rebuilt journals; so do a review
apply that pairs, unpairs or dismisses a move (from the assistant or `review
apply`) and the CLI's `journals process`.
`kassiber journals process --auto-pair` is the CLI equivalent. The assistant's
`ui.wallets.sync` and `ui.journals.process` tools rebuild without automatic
pairing, because their consent does not cover authoring transfer pairs.
Automatic pairing never recreates a pair the user deleted.
Automatic background and report-read syncs keep their journal policy. A queued
journal job reused by a later request keeps automatic pairing if either
request asked for it.

The daemon also serves `ui.journals.snapshot`, `ui.journals.events.list`,
`ui.journals.transfers.list`, `ui.journals.quarantine` and
`ui.journals.quarantine.resolve` from the open book.
The resolution applies one audited metadata change and may rebuild journals;
the reads never write.

The `ui.journals.process` route shares the freshness execution slot and
journal service. It runs directly without adding queue or source-state rows,
and grants no wallet, rate or graph transport authority. Its worker binds the
captured active book, checks cancellation and selection at journal phases and
before commit, and joins before locking, switching books or shutdown. The
terminal response is flushed before its deferred checkpoint completes. It
accepts no processing arguments; the shared `expected_scope` guard remains
available. The assistant's internal mutation runs the same service without
automatic pairing.

`ui.workspace.freshness.run` is the explicit book-set refresh path. It requires
`args.workspace_id`, loops through every profile in that workspace, recovers
interrupted jobs, enqueues wallet/rate/journal freshness work for each book,
and drains each book's due jobs without changing active context. Streaming
records use `ui.workspace.freshness.run.progress` and include the workspace and
profile/book currently being processed. The terminal payload groups per-book
results, rate-limit/backoff state, blocking-source counts, and a summary of
which books refreshed and which remain blocked.

Successful wallet-history jobs captured during a live daemon request publish
in-memory graph grants only after the response has been written (Assistant
callbacks publish after returning their result). An enabled automatic-sync pass
hands off after that pass returns. The freshness worker can service these grants
even when recurring background sync is off; without a grant it performs no graph
lookup. Graph work uses its own connection and does not hold the foreground sync
execution slot. Foreground recovery leaves running graph jobs to this worker.
Recovered jobs alone cannot authorize graph traffic.

Each graph pass scans at most 1,000 local rows, attempts at most 50 incomplete
transactions and reserves at most 250 uncached prevout fetches across the entire
pass. It stops starting new rows after 30 seconds; an in-flight lookup retains
its existing timeout. Electrum prevouts use `electrum_call_many` batches, with
cancellation checked between batches. Complete/local/cached graphs are skipped;
Liquid graphs already present on the row are never replaced. A private source
checkpoint advances the scan even past failed rows so the next sync can cover
leftovers. Job results contain counts only. Completion emits the existing
`ui.freshness.background` event, whose desktop query invalidation includes
`ui.transactions.graph`. A graph-only completion or graph worker failure
refreshes the display without requesting journal maintenance. A separate
book refresh can still request maintenance. Ordinary graph reads remain local; the desktop's
automatic wallet-backend lookup and the explicit lookup button are the only
graph reads that reach a backend.

When `background_enabled` is true, the daemon starts an opt-in freshness worker
while the app is running. The worker opens its own SQLite connection, enqueues
only policy-enabled sources that are missing, stale, failed, or past the refresh
interval, and drains one due job per pass so manual requests can still observe
and cancel jobs through the same tables. Because background passes have no
originating request, the worker reports through unsolicited event envelopes
(`event: true`, no `request_id`): `ui.freshness.progress` per job phase,
`ui.freshness.background` after a pass that enqueued or completed work, and
`ui.freshness.worker` for worker lifecycle errors. Background and worker-error
events name the book they ran for as `data.profile.id`; the desktop applies an
event only when that is the open book, and otherwise just re-reads the open
book's state, so an event delivered after a book switch cannot raise or clear
anything in the new book. Wallet and journal sources use the
general 15-minute background interval; market-rate sources use an hourly
interval by default. Kassiber checks `SELECT sqlite_version()` on each actual
connection, including SQLCipher after keying. WAL with `synchronous=NORMAL` is
used only on versions with the official WAL-reset corruption fix: 3.51.3 and
later, or the 3.50.7 and 3.44.6 maintenance branches and their later patches.
Affected or unrecognized versions use the rollback journal (`DELETE`) with
`synchronous=FULL`. This follows the [upstream SQLite WAL-reset advisory](https://www.sqlite.org/wal.html#walresetbug).
The fallback adds commit synchronization and makes readers and writers contend
more often; the explicit busy timeout still lets ordinary contention wait.
An existing WAL database is switched before schema or book writes. If another
connection prevents that transition, opening fails with
`database_journal_mode_unavailable`; close other connections and retry. This
configuration prevents using the known affected mode and does not repair an
already damaged database.

For SQLCipher databases, the daemon keeps the verified database passphrase only
as unlocked-session state so the background worker can open its own connection.
That reference is not persisted or logged, is cleared on lock, passphrase
rotation, and shutdown paths, and the worker drops its one-shot handoff after
opening the connection. The daemon's copy is zeroed when dropped; this is a
practical local-daemon boundary, not a guarantee that no other copy remains in
process memory.

First sync progress phases are `discovery`, `backend_fetch`, `decode_enrich`,
`import`, `rate_coverage`, `journal_refresh`, `done`, and `error`. The streaming
`ui.wallets.sync.progress`, `ui.wallets.sync_checked.progress` and
`ui.freshness.run.progress` records include the
phase plus source identifiers. When several wallets sync at once, each wallet's
prefetch records (`discovery`, `backend_fetch`, `decode_enrich` without a
`job_id`) keep their own order, but their interleaving between wallets is not
fixed. The per-job records that follow arrive one job at a time.

`ui.wallets.identify_onchain` (Reconcile's "Verify on chain") prepares the whole
reconciliation on the main thread, then looks up the transactions local history
cannot settle one by one on a worker thread that never touches SQLite. It
streams `ui.wallets.identify_onchain.progress` records (`checked`, `total`)
before the terminal report. `ui.wallets.identify_onchain.cancel` with
`target_request_id` stops the run between lookups; the remaining transactions
stay `unknown`, and the report carries `cancelled: true` and a warning saying how
far it got. A cancel that arrives before its run starts is held briefly and still
applies. When no lookup is needed, the report is returned directly.

Checkpoints are persisted per source. Electrum stores script-hash statuses,
known txids, dirty mempool scripts, header timestamps, and highest used branch
indexes; repeated syncs batch `blockchain.scripthash.subscribe` and skip
unchanged history/tx/header calls. Esplora stores script stats fingerprints and
known txids; unchanged scripts skip paged history. BTCPay stores page
fingerprints, stable ids, stop reasons, and pagination cursors. Repeat BTCPay
syncs treat a page as unchanged only when both stable ids and the metadata
fingerprint match, stop the head scan after a bounded unchanged-page window, and
advance a deep-audit cursor over older pages so older comment, label, invoice,
or payment metadata edits can still be discovered without walking the whole
history every background pass. Rate jobs reuse the existing
`rates_checked_minutes` cache and do not run destructive rebuilds in background
freshness work.

## Import originals

The desktop uses `ui.attachments.import_sources` to list references and
`ui.attachments.preview_original` for one page. Both require the current
`expected_scope` and one of `transaction` or `wallet`. A wallet preview binds
`batch` and `sha256` to that connection. It takes an optional one-based
`start` and a zero-based CSV `member` for Bitfinex Reports archives.
A Bitfinex member without rows returns `empty: true`, and one that cannot
be previewed returns `unavailable: true`. Both retain `member` and `members`
so the other CSVs remain accessible.
For a mapped workbook, both previews use the worksheet and header saved
with that batch. The caller cannot select a different sheet.
Wallet requests are read-only. Files marked `prices` belong to a profile-wide
price import linked to a payment in the wallet. They confer no rollback rights.
The wallet list covers up to 200 recent direct runs and 200 recent linked
price imports. For transactions the preview, `export_evidence` and
`restore_original` operations also bind the batch and SHA-256 to that
transaction. A managed attachment export names its attachment ID and
exactly one owner in the active book. Use `transaction` for a payment or
`document` for a file attached directly to an external document. Export
writes a new file, and recovery reads a user-selected file with the exact
recorded hash. These private attachment operations are excluded from AI
tools, MCP and the desktop's shared reply cache.

## Source coverage

Rust-only kinds (desktop-invokable, in both allowlists; also AI tools and MCP
tools at their grants) for [source coverage](desktop.md#sources-live-sync-and-file-snapshots):

| Kind | Arguments | Writes | Answer |
| --- | --- | --- | --- |
| `ui.sources.coverage` | `period_end?` (`YYYY-MM-DD`, default today), `wallet?`, `check_file?` (needs `wallet`) | nothing; a `stat` of a remembered import file, and with `check_file` a bounded hash of it | `period_end`, `period_end_default`, `summary` (counts per state and `needs_action`), `sources` (per wallet: `source_mode`, `covered_from`, `covered_through`, `freshness_state`, `reason`, `action`, `needs_action`, `live`, `file`, `transactions`, `attestation`, `attestation_gap`, `scan_warnings`; `file.source_file_remembered` only when true; with `check_file`, `file.source_file_check`) |
| `ui.sources.attest_coverage` | `wallet`, then `kind` (`no_activity_after`/`closed_on`) + `date` + `note?`, or `clear: true` | the wallet's `config_json.coverage_attestation` | `wallet_id`, `wallet`, `previous`, `cleared`, `source` |

Both refuse unknown arguments. The read is classified `read`, the attestation
`accounting_decisions` (the CLI's `wallets coverage` and `wallets
attest-coverage` likewise). `ui.overview.snapshot` embeds each connection's
coverage for today and derives its `status` from it. Neither kind contacts a
network.

## BTCPay store groups

`ui.sources.groups` (no arguments; Rust only, desktop-invokable, an AI and MCP
`read` tool) groups wallets by the BTCPay store that pays into them, for the
Wallets list. It reads the routes setup stored and writes nothing:

- a BTCPay wallet source (`wallet_source`) or payment ledger
  (`payment_ledger`): a `custom` wallet whose config names the store;
- a wallet the user tracks (`mapped`): its `btcpay_provenance` routes, and a
  Lightning wallet's `btcpay_lightning` links (a store's `BTC-LN` or
  `BTC-LNURL` settles in it);
- records-only methods (`records_only`): `provenance_only` account routes
  whose method no wallet in the group books.

The answer is `summary` (`groups`, `backends`, distinct `wallets`) and
`groups`, named stores first by name, then unnamed ones. Each group has `key`
(`btcpay:<backend>:<store_id>`), `kind` (`btcpay_store`), `backend`,
`store_id`, `label`, `label_source`, `wallets` and `records_only`; each member
has `wallet_id`, `label`, `kind`, `role`, `payment_methods` and `store_count`
(2+ when stores share the wallet, which then appears in each group). Payment
methods carry `id`, `rail`, `settlement` and an English `label`, in rail order
(on-chain, Liquid, Lightning, LNURL, Bark, other plugins).

A group with stored sync information includes `record_sync` with
`last_success_at`, `failed`, `invoices_seen` and `payouts_seen`. The counts
describe the last successful fetch for that backend and store, which can
be incremental. A `null` payout count means payouts were unavailable or
omitted on that fetch. Zero means the payout read succeeded and returned
no rows. A failed attempt preserves the last successful timestamp and counts.
The read excludes server error messages and raw invoices.

The group takes its `label` from the mapped route's optional `store_name`
or the invoice-only route's label (`label_source: "route"`). The fallback is
the store portion of a generated wallet name, `<connection> - <store> - <method>`
(`"wallet_label"`). Without either source the label is `null`. A group
is display structure: it never grants ownership, moves a balance or decides a
tax fact, and each wallet keeps its own sync and pairing rules.

`ui.connections.btcpay.attach` (`{wallet, backend, store_id,
payment_method_id}`; Rust only, desktop-invokable, `operator`, not an AI or
MCP tool) is the Wallets list's "Add to store…": the desktop form of `wallets
attach-btcpay`, one payment method per request, and it makes no network
request. An on-chain method appends a `btcpay_provenance` route as before. A
Lightning method (`BTC-LN`, `BTC-LNURL`) needs an LND, Core Lightning, NWC or
Phoenix wallet: it appends a `btcpay_lightning` link to that wallet and keeps
the store's invoices as records (a `provenance_only` route; attach fetches
nothing). A later provenance sync suggests a link from an invoice payment to
one of the wallet's transactions only when exactly one transaction matches,
and the suggestion stays unreviewed until the user accepts it. It refuses with `conflict` (`reason:
payment_ledger_books_lightning`) while a payment ledger books the same store's
Lightning, which would count those payments twice, and BTCPay setup refuses a
payment ledger for a store whose Lightning a wallet already takes
(`mapped_to_wallet`, or `configured_via_other_key` when the link was made
through another saved key for the same server). Like every wallet config change it marks journals for
reprocessing.

`ui.connections.btcpay.detach` (`{backend, store_id, payment_method_id,
wallet?, if_present?}`; same authority as attach, no network) undoes one link.
With `wallet` it removes that store method from the wallet's
`btcpay_provenance` or `btcpay_lightning` (a Lightning store keeps its
invoices as records); without, it deletes the store method's invoice-only
route, and records already fetched stay. Removing an on-chain mapping retires
automatic payment prices for that store and wallet. Manual prices and
applied reviews remain. A mapped wallet refresh checks all store claims before
pricing and reports a price change as `journal_invalidated` on the wallet.
Detach refuses a link that does not exist
unless `if_present` is set (then a missing route answers `records_removed:
false` and a missing wallet link answers the unchanged wallet), and the
backend name is taken as stored, so a link outlives a deleted backend. Wallets
setup imported from BTCPay are not links: they are archived or removed as
wallets. When a store switches its payment plugin (a Bark wallet to an LND
node, say), the user syncs the old payment ledger once more, archives it,
whose history stays booked, and links the new wallet; the attach guard skips
archived ledgers and checks every saved key of the same server, a link to
either Lightning method guards the whole `lightning` group, and a payment
ledger refuses to sync (`conflict`, `lightning_linked_to_wallet`, before any
request) while its store's Lightning is linked to a wallet. Attach and detach
read and replace the link list under one write lock. `btcpay provenance sync
--all` selects a store through its invoice routes, wallet sources, payment
ledgers and `btcpay_provenance` mappings, not through a Lightning link alone:
removing a store's invoice route stops its invoice fetches only when no other
route selects that store.

When refreshed invoices invalidate an automatic receipt price,
`ui.btcpay.provenance.sync` returns `journal_invalidated: true`. Wallet
syncs propagate this flag from their invoice refresh. A store refresh can
remove an unsupported automatic price. Applying a replacement requires
a successful wallet sync.

The Transactions list's `paymentMethod` (and its network filter) reads a
BTCPay wallet's rows by what each row was, not by the wallet's name: a Bark
wallet's own movements are `Ark`, its Lightning sends and receipts
`Lightning`, and its on-chain receipts, sends, boards, offboards, exits and
their fees and claims (`exit-fee`, `exit-claim`) `On-chain`; a payment ledger's rows follow their payment method (`BTC-LN` and
`BTC-LNURL` are `Lightning`); a BTCPay wallet source follows its stored payment
method. This changes only the display: stored rows and journals are as before.

## Backend certificate kinds

`ui.backends.certificate.fetch` (`{name}`) and `ui.backends.certificate.trust`
(`{name, fingerprint, revision}`) are the desktop's half of the
[self-signed certificate flow](backends.md#self-signed-certificates). Each is
one explicit user action for one saved backend: fetch returns `backend`,
`kind`, `host`, `port`, `fingerprint_sha256` (uppercase, colon-separated),
`subject`, `issuer`, `not_before`, `not_after`, `self_signed`, `names`,
`replaces_fingerprint_sha256`, `clears_insecure` and `revision` (an opaque
digest of the backend's transport settings), never the URL or the certificate
itself; trust refuses a `revision` the backend no longer has with
`backend_certificate_config_changed` before connecting, then fetches again, refuses a different fingerprint with
`backend_certificate_mismatch`, and adds `trusted` and the pin's
`certificate` path. Fetch is `operator` like the connection tests; trust is
`admin`. Neither is an AI or MCP tool, and no read, status or listing reaches
them.

For a backend the Add backend form describes but has not saved, both take
the candidate instead of `name`: `{kind, url, proxy?}` for fetch and
`{kind, url, proxy?, fingerprint, revision}` for trust (`name` together with
any of these is a `validation` error). The `revision` is then a digest of the
candidate's kind, URL and proxy, checked against the trust request's own
values before connecting; `backend` is null in both replies. Trust writes the
same pin file and returns its `certificate` path without saving or changing
any backend row; the form saves it with the new backend. An unpinnable
certificate's error details carry `reason` (`expired`, `not_yet_valid`,
`unsupported`), `host`, `names`, `not_before` and `not_after`.

## Lightning node kinds

`ui.reports.lightning_profitability` is a book read: `args.connection` (a
wallet id or label) and optional `args.start` and `args.end` (whole UTC days,
`YYYY-MM-DD`). Amounts are integer msat. `summary` is null until the node was
synced once by a build that stores its earnings
([Lightning result](lightning-opsec.md#the-lightning-result)).

`ui.connections.node.snapshot` contacts the node. It routes through the book
service in
[`crates/kassiber/src/real_store/lightning.rs`](../../crates/kassiber/src/real_store/lightning.rs),
which calls the LND and Core Lightning clients in
[`crates/chain/src/lightning`](../../crates/chain/src/lightning.rs). The
request takes `args.connection` (a wallet id or label that resolves to a
Lightning-kind wallet) and optional `args.window_days` (default 30, max 365).
The daemon resolves the wallet and dispatches the read for its kind. `lnd` and
`coreln` are registered; `nwc` is a Lightning kind without an adapter. Any
unregistered kind returns a `lightning_adapter_unavailable` error envelope so
the desktop can surface the unavailable-adapter state without inventing data.

The registered kinds report every capability (`nodeSnapshot`,
`routingProfitability`, `channelBalances`, `channelLifecycle`, `forwardEvents`,
`invoiceActivity`, `paymentActivity`, `onchainBalance`). Capability blocks
exposed to the desktop use these camelCase booleans; they never include
peer pubkeys, channel funding outpoints, short channel ids, descriptors,
backend URLs/tokens, raw wallet config, or other identity graph data.

Only this explicit request grants node acquisition; book open, status and
configuration reads remain inert. Scope/config changes between resources
refuse before another read or publication. Transport errors retain the
documented raw-response redactions. The AI tools of the same names return the
redacted variants described in [Lightning discard policy](lightning-opsec.md).
The port record is the
[Lightning product checkpoint](rust-shell.md#lightning-profitability-product-wiring-r5).

## Encrypted database

When the active project's `kassiber.sqlite3` is SQLCipher-encrypted, the daemon
still bootstraps through the normal runtime path: it accepts
`--db-passphrase-fd <FD>` for that selected project and falls back to an
interactive prompt only if a controlling TTY is attached. The desktop's
supervisor uses the existing `auth_required` challenge and a secret-store bridge whose
passphrase reply is consumed in daemon memory; terminal broker workers use
inherited anonymous fds and never put the passphrase in daemon JSON.

## Public Bitcoin output descriptor

`ui.wallets.output_descriptor` is an explicit desktop-only, admin-class
request. It requires `expected_scope` and an exact `wallet` id in the active
book. It returns just that id and a checksummed `descriptor` built from
typed public Bitcoin keys. A combined policy must expand back to the wallet's
receive and change branches. Invalid or ambiguous material fails without
returning the parser input. Liquid, Silent Payments and spending keys are
excluded. There is no backend request, file argument, AI tool or MCP tool.
The desktop excludes this reply from its shared cache.

## Signature checks

Four kinds report which keys signed a Bitcoin payment and hold the user's names
for them. All require `expected_scope`, checked again in the snapshot that reads
or writes, read only the active book and contact nothing. The two reads also have an [AI and MCP projection](ai.md) without
fingerprints. Checking and renaming are desktop-only and admin-class.

- `ui.transactions.signatures` takes an outgoing Bitcoin `row` and returns its
  wallet's rule (`required` of `total`, and `policy`, a hash of the network,
  threshold and keys), the saved `checks` newest first, their `count` and
  `next` for the following page (`through`). Each check has `source`
  (`witness`, or `psbt` for one recorded on a proposal by another build),
  `wtxid`, the time of the first check and the `keys` that signed. `versions`
  says that the payment was checked with different signer sets; a transaction
  ID leaves out the signatures, so both can be valid. Once there is a check,
  `stored` is the `wtxid` of the version in the book. `unchecked` is true until
  that version has a check: a verified signature stays valid, so the desktop
  offers no second one.
- `ui.transactions.signatures.verify` takes `row` and the `policy` just shown.
  It needs a current sync (`signature_sync_required`). It takes every previous
  output and key origin from the wallet, verifies each signature over the
  whole transaction (`SIGHASH_ALL`, or a Taproot key-path signature with the
  default hash and no annex) and runs each script on its witness. A foreign
  input, a missing or invalid signature (`signature_invalid`) or different keys
  on different inputs (`signature_mixed_keys`) saves nothing.
  Checking the same version again adds no entry.
- `ui.wallets.signers` takes a `wallet` and returns its rule, `signers`
  (master `fingerprint`, `name` and `number`, the key's place in the list), a `revision` and the checked `payments`
  by latest check.
- `ui.wallets.signers.rename` takes `wallet`, `policy`, `revision` and all
  `names` by fingerprint. Names are distinct, at most 40 characters, or empty.

Covered wallets are descriptor wallets with matching receive and change
branches: native SegWit single-key and sorted multisig, and key-path Taproot.
Others return `supported: false`. `first_save` is true until this project has
a saved name or check; the desktop then says that
[older builds cannot open it](database-compatibility.md#opt-in-schema-groups)
afterwards. A changed rule or key set starts a new history. A saved check keeps
the names of its time; a key named only later shows its current name with
`named_later`. A check proves which keys signed the
stored transaction, not who held them, when they signed or in what order, and
anyone who can write to the book can alter it. The kinds change no balance,
journal, tax or ownership data.

## Signed messages

`ui.wallets.verify_message` (admin, desktop only) takes exactly `address`,
`message` and `signature` and returns the `address` and a `result`. It opens no
book, contacts nothing and stores nothing, so it neither needs `expected_scope`
nor changes ownership evidence. The message counts byte for byte; spaces and
line breaks in the address and the signature are ignored. The desktop's message
field turns CR LF into LF, and some signers normalize Unicode first; such a
message ends as `invalid`.

| `result` | Meaning |
| --- | --- |
| `valid` | the signature was made for this message with the key of this address |
| `invalid` | it was not, or it is damaged |
| `unsupported` | an address or kind of signature this check does not cover; it may be good |

Covered are [BIP322](https://github.com/bitcoin/bips/blob/master/bip-0322.mediawiki)
"simple" signatures for P2WPKH and key-path P2TR addresses, with or without the
`smp` prefix, and the older Bitcoin signed message format for P2PKH, P2WPKH and
P2SH-P2WPKH addresses with the header conventions of both BIP137 and Electrum.
Multisig, script paths, timelocks and BIP322's "full" and "proof of funds"
formats are `unsupported`: they need a script interpreter. An address that
cannot be read is refused with `invalid_address`. Kassiber creates no request
to sign and never signs.

## Wallets that can sign for a source of funds

`ui.source_funds.signers` (admin, desktop only) takes `expected_scope` and the
`transaction` row of a deposit. It answers which wallets can sign for the
[path to it](kassiber-proof.md#coins-held-since-before-a-day): `wallets`, each
with `wallet_id`, `label`, `address` and `path` (null without a key origin), the
`message`, its day `signed_on`, and the day `before`. `wallets` is empty when
the statement would not hold. It reads the book and asks no server. The export
takes the signatures as `signatures` (`WALLET_ID=SIGNATURE`) and `signed_on`,
together with `proof: true`. It refuses a missing one with
`proof_signature_missing`, with the same answer in `details`, and one that does
not fit with `proof_signature_invalid`, before it asks a server.

## Raw transaction bytes

`ui.transactions.raw` is an explicit desktop-only, admin-class read. It
requires `expected_scope` and takes a transaction `row` of the active book. The
row must be a Bitcoin observation with a transaction ID. The bytes come from
the row's own stored observation or the wallet's stored BDK history, which
needs no current sync. They must hash to the row's transaction ID. Stored
copies, or a stored `wtxid`, that disagree on the witness are refused with
`transaction_bytes_inconsistent`.

`lookup: "wallet_electrum"` additionally allows one request to the wallet's own
Electrum server when no bytes are stored
([conditions](privacy-and-security.md#external-requests-complete-list)). A
failed request returns `supported: false` with `reason: "electrum_failed"`.
Other rows without bytes return just `supported: false`. The read never writes.

A result holds `row`, `txid`, `wtxid`, `hex`, `source` (`local` or
`wallet_electrum`) and `fields`. Fields cover every byte once, in wire order:
`at` and `len` count bytes, `kind` names the field and `value` holds its
decoded number, address or signature hash type. `part` (`input`, `output` or
`witness`), `index` and a witness `item` locate it. A witness stack past the
item limit stays one `witness_data` field. The desktop only displays these; it
does not parse transactions. The reply is excluded from its shared cache.

## Reveal kinds (local-auth round-trip)

`wallets.reveal_descriptor` and `backends.reveal_token` return raw secret
material — descriptor bodies, blinding keys, BTCPay/RPC tokens. For an
encrypted database, even when the daemon already has the database open with
the user's passphrase, the first reveal request returns:

```json
{"kind":"auth_required","schema_version":1,"data":{"scope":"reveal_token","label":"Re-enter database passphrase to reveal backend 'btcpay'"},"request_id":"reveal-1"}
```

The client then resends the same request with `args.auth_response =
{"passphrase_secret": "..."}`. The daemon verifies by opening a throwaway
SQLCipher connection against the on-disk file; a wrong passphrase returns the
structured `local_auth_denied` error envelope. This is a UX gate, not
cryptographic separation — once the daemon is running with an unlocked DB it
can read every credential. The auth round-trip exists so a compromised UI
process cannot silently siphon secrets without surfacing a re-prompt.
Plaintext databases have no database passphrase to re-check, so reveal clients
must send `args.auth_response = {"plaintext_reveal_ack": "COPY LOCAL SECRET"}`
after the user types that exact acknowledgement.
The desktop wallet detail screen allowlists only `wallets.reveal_descriptor`
from this owner-reveal surface. It uses the passphrase round-trip for encrypted
books or the plaintext acknowledgement for unencrypted books, then copies the
stored descriptor material as one clipboard payload. When the wallet stores
separate receive and change descriptors, both raw descriptor strings are
included on separate lines; when the wallet stores a combined multipath
descriptor, that single string is copied unchanged. The desktop still cannot
invoke arbitrary backend-token or raw-config reveals.

The supervisor and any client must redact `passphrase_secret`, `token`,
`descriptor`, `change_descriptor`, `blinding_key`, `auth_header`, `password`,
and `api_key` fields from any persisted log line.
The daemon also redacts secret-shaped strings and sensitive detail keys at the
error-envelope boundary before responses cross into the desktop app or UI
state. Provider-controlled AI error bodies are treated as hostile and are
size-limited plus redacted before they become `error.details.body`.


### Desktop backup and restore

The unlocked desktop can list `ui.backup.checkpoints` and remove one with
`ui.backup.checkpoint_remove` using its `checkpoint_id` and `confirm: "DELETE"`.
Removal fails while a chat or upgrade holds the point and invalidates any pending
preview as soon as the archive is deleted. If the directory sync then fails,
the reply includes `removed: true` and `warning: checkpoint_directory_sync_failed`.
These admin operations and restore
are unavailable to the model and MCP. Inventory includes managed file,
export and checkpoint sizes plus migration and recovery warnings.
The inventory reports `database_encrypted` for the open project and
groups upgrade points first. Their IDs end in `-upgrade`
and their `upgrade` field is true. The fields `upgrade_bytes`,
`upgrade_limit` and `upgrade_retention_pending` describe these copies.
The `checkpoint_bytes` and `limit` fields remain specific to AI points.
Each row reports `encrypted`. Per-point and category sizes include the
full attachment payload. `restore_bytes` totals the two groups with shared
attachment objects counted once. Both groups use the same confirmation
and deletion paths.

To preview an [upgrade](privacy-and-security.md#upgrade-restore-points)
or [AI restore point](privacy-and-security.md#automatic-ai-restore-points),
send `ui.backup.preview` with `checkpoint_id`. Encrypted points also require
`database_passphrase_secret` from capture time. Only project-local
`-plain-upgrade` points can skip this password and they require a plaintext
target. The daemon checks the manifest against the directory and identifier
and verifies the companion files before exposing the preview.
The preview includes current and incoming counts of wallets, transactions,
attachment records and journal quarantines across all books. Counts alone
cannot show edited fields, ownership changes or tax effects. The normal
restore confirmation and freshness checks apply. Finish active chats first.

`ui.backup.export` accepts a native-selected absolute `.kassiber` `path` outside
the active container and `backup_passphrase_secret`; it uses the unlocked
SQLCipher session and atomically writes the age archive.

`ui.backup.preview` accepts `path`, `backup_passphrase_secret` and
`database_passphrase_secret` (the database password at backup time). It decrypts
and validates a snapshot, checks database integrity, and returns target/source
book summaries, replaced paths and a ten-minute opaque `token`. No passphrase
is retained in the preview. Each daemon retains at most one preview; cancel,
lock, project switch, shutdown and expiry remove its temporary files.

`ui.backup.apply` requires that token and `confirm: "RESTORE"`. The target
container, database generation and staged contents must still match. The daemon
quiesces workers, rechecks the target under exclusive project maintenance,
checkpoints and closes the database before using the shared staged installer.
The installer prepares all copies before replacement, preserves current data
(including exports and SQLite sidecars) in `pre-restore-*`, and rolls back
installation failures. Projects using `satbooks.sqlite3` keep that live
filename and its matching sidecars. Their restore journal records the name
in version 2 so recovery works even between renames. Current layouts keep
version 1. Archive and pre-restore copies use canonical `kassiber.sqlite3`
member names in both cases. The restored session stays locked; credential settings
are invalidated and never enrolled implicitly. Post-install unlock-setting
failures return `restored: true` with `warning: restore_unlock_settings_failed`.
Analysis-job admission remains closed during installation. Cancellation waits
up to five seconds for computations to finish and close their dedicated
SQLCipher handles, including jobs whose receipts were already cleared. A
timeout returns `project_in_use` before closing or replacing the active DB.
Post-close failures carry `error.details.locked: true`; the desktop discards
the consumed preview and returns to unlock with a localized notification. An
incomplete rollback also provides `recovery_path` so the original copy can be
recovered before reopening.

`ui.backup.cancel` accepts the token and removes its staging tree. File-picker
cancellation sends no export/restore action. Once an explicitly confirmed
installation starts it runs to completion or rollback; it is not interruptible
halfway through replacement. These actions are desktop-only, absent from AI
tools, and never synchronize backup files or credentials.

## Legacy hygiene snapshot

`ui.privacy_hygiene.snapshot` is the existing local Phase-1 transaction/inventory
scorer. Its native implementation preserves active context, optional `wallet`,
`transaction` and `limit` arguments, public findings and coverage states. The
CLI launches it through `kassiber daemon`; there is no corresponding new CLI
command. `reports privacy-hygiene` and `ui.reports.privacy_hygiene` remain the
distinct configuration report. The scorer performs no network request or
accounting write. Its [native acceptance](rust-shell.md#legacy-hygiene-daemon-acceptance-r5-privacy-legacy)
records wire, table, routing and unhandled-diagnostic parity.
