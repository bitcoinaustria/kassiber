# MCP server for external agents

The `profiles_settings` read tool shares the assistant's active-book
projection. Optional `pool` and `method` compare a [tax scenario](tax-variants.md)
using processed local inputs. Results are planning totals. Neither book
selection nor saving rules is available through this tool.

`kassiber mcp serve` lets an external agent (Claude Code, Codex, Claude
Desktop, Cursor, Maple Work, or any other MCP host) work in a Kassiber book through typed
tools over stdio. It is the agent-facing counterpart of the in-product
Assistant: the same tool catalog, argument validation, AI projections,
executors, and result redaction, within the access the user grants.

## What it is and is not

- **Local stdio only.** The host launches `kassiber mcp serve` as a child
  process. There is no listener, no loopback socket, and no HTTP transport.
  Optional server/REST operation stays outside the accepted scope.
- **Within the user's grant.** The user chooses what agents may do, using the
  [operator broker's](operator-broker.md#capabilities) cumulative capabilities:
  - `read`: every read-only Assistant tool. Reads are strictly read-only:
    no journal rebuild, no freshness sync, SQLite `query_only` on, so a report
    with stale inputs returns its stale/blocked state and the agent is told to
    ask the user to run `kassiber journals process` or a sync. Reads served
    from the derived chain-analysis index (queries, entropy, Privacy Mirror)
    work while that index is current and otherwise return
    `derived_state_stale`. The balance, portfolio and history reports
    identify the book's `fiat_currency`. On an Austrian EUR book,
    `reports_tax_summary` includes the core's indicative estimate for the
    requested or latest available tax year, subject to report blockers.
  - `operator`: also journal processing, maintenance settings, report and
    source-of-funds exports, source-of-funds sources, links and evidence,
    documents, attachment copies, saved views, local chain-analysis cases,
    labels and watches, and the tools that leave the machine: wallet sync,
    rate rebuild and live rates, maintenance runs, node and Lightning reads,
    and chain-analysis acquisition. File imports are chat-only (they need an
    attachment), so agents have none. The read-only `imports_list` tool can
    show whole-import dates and counts with `history: true` and no wallet.
    Pass the last whole-import ID as `before` to see older entries.
    Before a read, stale journals (and the
    derived chain-analysis index) are refreshed locally, the same refresh the
    desktop runs when a report opens. For a confirmed payment,
    `reports_export` with `report=transaction_confirmation` and `format=pdf`
    saves one receipt in the pinned book's reports directory. The host
    receives metadata only and cannot choose a path or fetch the preview.
    A `transaction_confirmation_published` error means the PDF was written
    before the directory sync, database commit or book cleanup failed.
    Check the reports directory locally before requesting another copy.
    For a summary or wealth report, pass either `wallet` or a non-empty
    `wallets` list. Full reports support only `wallet`. Other report types
    reject wallet filters, including Austrian tax exports. Full XLSX
    exports default to `verify=false`. Requesting `verify=true` adds
    verification sheets with entries from **all wallets** in the pinned
    book, including for a wallet-filtered report. The host controls
    approval. The writer rejects verification with privacy mode and any
    options unsupported by the requested report and format.
    For the Austrian annual report, `reports_export` with
    `report=austrian_e1kv`, `year` and `format=all` saves the PDF,
    workbook and CSV folder under the existing operator grant. If
    `complete` is false, only the listed artifacts were confirmed.
    Check the folder before retrying. `capital_gains` supports only CSV.
    The read grant includes `wallets_groups_activity` for observed payments
    in the selected book. Supply the group and version from `wallets_groups_list`
    and a page number starting at zero. Repeated observations in one account
    return a count without individual record details.
    For `wallets_utxos`, an explicit zero-based `inventory_page` requires
    a matching number in the result. Each page is a separate snapshot.
    Check wallet, freshness, totals and outpoints before combining pages.
    Agents can also edit [Bitcoin account groups](desktop.md#bitcoin-account-groups)
    in the pinned book once the user has saved the first group in Kassiber.
    That first save upgrades the entire project database and permanently
    prevents older Rust builds without group support from opening any of its books.
    The legacy Python app ignores groups.
    If `wallets_groups_options` returns `activates_group_schema=true`, ask the
    user to review compatibility in Kassiber. Even with the highest grant,
    `wallets_groups_save` returns `interaction_required` with
    `details.reason = account_group_upgrade_required` until the user enables
    groups. Read fresh options afterwards.
  - `accounting_decisions`: also quarantine resolution, review batches,
    transfer pairing and dismissal, custody and component reviews, loan
    marks, source-of-funds and BTCPay provenance reviews, transaction
    metadata edits (notes, tags, exclusions, classification) and reverts, and
    auto-pair rules.

  Each tool is classified through the broker's exact-path registry by the
  daemon kind it executes (`call_capability` and `mcp_tools` in
  [`crates/mcp/src/tools.rs`](../../crates/mcp/src/tools.rs)). Read tools whose
  daemon kind is `operator` only because a direct read refreshes journals
  (reports, report blockers, review contexts) are reads here; anything that
  leaves the machine needs at least `operator`. Tools above the grant are not
  listed, and a call to one returns `mcp_grant_insufficient` naming the grant
  it needs. Admin-class work (secrets, backups, passphrases, deletes,
  `imports rollback`, provider and agent configuration) is never exposed at
  any grant, and neither is a tool whose kind the registry does not classify.
- **Agent access.** `full` or `restricted`, with the
  [per-provider meaning](ai.md#agent-access): `full` gives unprojected results
  and the custody-gap, coverage, lineage, and chain-analysis source and
  acquisition tools; `restricted` hides those tools and projects
  chain-analysis results. The agent's model counts as off-device either way.
  With full access, even the read grant includes `wallets_addresses`. This
  tool requires the server to pin the workspace and profile by ID.
  Labels can be reassigned to another book. The host approves each call
  under its own policy. Supply the exact `wallet` ID in
  the pinned book, `branch` (0 receive or 1 change), starting `index` and
  `count` (1–20). The local Bitcoin checkpoint links the returned addresses
  to that wallet, observed output counts, unspent coin counts and integer
  `balance_msat`. Repeated calls can link larger ranges. This tool cannot
  reserve an address or write a CSV. An address with no observed output
  may already have been used.
  `transactions_signatures` and `wallets_signers` need the same full access and
  pinned IDs. They share the names the user gave a Bitcoin wallet's keys and
  which keys signed the checked payments, never a key fingerprint. Checking a
  payment and naming keys stay in the desktop.
  The Assistant's [local calculations](ai.md#local-calculations) end the
  provider conversation before reading signing rules. External MCP clients
  cannot invoke `execute_javascript` at any grant. A direct signer read over
  MCP sends the result to the host, whose approval policy governs the call.
- **Not chat-only tools.** Tools that need a chat attachment
  (workbook tools, `wallets_analyze_file`, attachment import, keeping a chat file as
  evidence), a desktop handoff card (the
  `request_input` tools), a chat visual, a cross-book view, a PSBT or dataset
  the desktop staged, the desktop daemon's background jobs, or its per-process
  egress ledger are not exposed. Book pinning still applies: one call reads or
  changes one book.
- **Writes use the Assistant's executor.** A mutating tool runs through the
  same executor and plan-bound validation as the in-app Assistant
  (`_execute_mutating_ai_tool`): review batches need their unchanged artifact
  and digest, custody and component reviews their expected input version,
  acquisition its server-recomputed plan, exactly as in chat. The MCP host's
  own tool approval is the consent; Kassiber shows no card. SQLite
  `query_only` is turned off only for the duration of an allowed write or of
  the local refresh before an `operator` read; the read itself stays
  `query_only`.
- **Transaction questions use the same amounts as chat.** For
  `transactions_list` and `transactions_search`, an amount sort selects
  individual observations. With `transactions_search`, set `query_field` to
  `description`, `counterparty` or `note` when the user specifies that field.
  Otherwise a wallet or tag can also match. `transactions_extremes` ranks by principal,
  even for withdrawals. Filter by asset and check ties. Use the
  [count and summary views](daemon.md#transaction-observations) when the
  host needs totals. The desktop's Private sharing previews and ranked
  edit confirmation apply to chat. The MCP host controls what the model
  sees and authorizes edits. Check the exact ID and scope there.
- **Encrypted projects get a restore point per mutating call.** The shared
  executor takes it before the authorized action and refuses the write if
  capture fails. Many calls can exhaust the five-point history quickly.
  The host cannot list, delete or restore these copies. Use the desktop for
  [project recovery](privacy-and-security.md#automatic-ai-restore-points).
  Direct CLI writes and maintenance accompanying reads are outside this flow.
- **Attributable.** Where the core records an author (transaction metadata
  history, review receipts, transfer and custody decisions), writes are
  authored as AI-tool writes, as in chat. A custody review is also recorded
  in the custody AI audit with
  provider kind `mcp`, the host's self-reported client name (from
  `clientInfo`, display only, or `unknown`), and the consent decision
  `mcp_host`. Each write also leaves a redacted entry in the RAM log ring.
- **Egress only at `operator` and above.** Launch, `server/discover`,
  `tools/list`, and every tool not annotated `openWorldHint: true` are local
  at every grant; reads never run the opt-in freshness sync, even when the
  book enables it. The annotated tools (the syncs, rates, maintenance runs,
  the node and Lightning reads, `backends_query`'s network questions, the
  holdings check `wallets_checkpoints_check`, the price download
  `rates_history_fetch`, and
  chain-analysis acquisition) need at least
  `operator` and contact only the destinations their CLI equivalents use.
  Two of them grant later egress instead: maintenance settings can turn on
  the book's background refresh and report-read sync for the desktop, and a
  recurring source authorization lets the desktop daemon acquire. Offline
  mode and `KASSIBER_NO_EGRESS` still block all of them (see
  [privacy and security](privacy-and-security.md#external-requests-complete-list)).
  A regression test runs launch, listing, and reads at the widest grant, with
  the book's report-read sync enabled, under a socket guard that also blocks
  loopback.
- **No secrets.** Tool results pass the Assistant's AI projections and then
  `redact_ai_tool_result` again at the MCP boundary: no descriptors, xpubs,
  wallet configuration, tokens, local paths, or URLs. Nothing offers shell,
  filesystem, or CLI dispatch. BTC amounts stay exact integer msat.
- **Not a new authority.** The same OS user could already run the CLI under
  the same capability levels through the broker; the grant caps what an agent
  reaches, and only the user can widen it.

## Turning it on

External agents are off by default. Until the user turns them on, the server
still lists the tools of the recorded grant but every call returns
`mcp_disabled`. Two ways turn them on:

- the desktop app: **Settings → Assistant → External agents**, which shows
  **Allow agents**, the grant (**Read**, **Read and operate**, **Accounting
  decisions**), a **Restrict results** switch, what the selected grant allows,
  and then the permanent setup (a command or JSON config running
  `kassiber mcp serve --desktop`) for the host picked under **Set up in**,
  which works across every book you open and allow in Kassiber without
  reconfiguring your MCP client. A first enable preselects **Accounting
  decisions** with full access; a recorded choice is kept. Changing the grant
  while agents are on ends any active desktop session so the next start leases
  the updated grant;
- `kassiber mcp enable [--grant read|operator|accounting_decisions]
  [--agent-access full|restricted]` in the user's own terminal. It describes
  what the chosen grant allows, asks for confirmation, and refuses
  `--machine` and non-interactive callers, so an agent can neither turn
  itself on nor widen its own grant. Omitted flags keep the recorded choice
  (`read` and `restricted` for a first enable).

`kassiber mcp disable` or the desktop switch turn agents off again, and
`kassiber mcp status` reports the state with `grant` and `agent_access`.
`kassiber mcp tools` prints the definitions at the current grant. AI features
are the master switch: while they are off in the desktop, calls return
`ai_features_disabled`, and the external-agents choice is kept for when AI is
turned back on.

The choice lives in `config/agent-access.json` in Kassiber's per-user state
directory, beside the update-check consent. The file is owner-only and holds no
secrets. The desktop writes it through `ui.agent_access.configure`
(`mcp_enabled`, `ai_features_enabled`, `grant`, `agent_access`), and every
call re-reads it before resolving any project; an unreadable file counts as
off. A file without `grant` and `agent_access`, written before grants
existed, keeps its earlier behaviour: `read` and `restricted`. So does any
value this build does not recognise, `admin` included.
## Disclosure

Everything a tool returns goes to the agent host and, through it, to whatever
model the host uses. That model may be remote, and the host may persist
transcripts and the server's stderr. Registering the server with a host is the
user's decision to disclose the book's read projections to that host, and the
grant is their decision about what that host may change. At `operator` and
above, the host's own tool approval is the only prompt before a change, so its
approval settings matter; a host that auto-approves tools turns the grant into
standing permission.
Kassiber cannot see or control the host's model or provider. The server writes
nothing to stderr and logs only to the bounded RAM ring; see
[logging](logging.md).

The existing read grant includes the filtered timeline in `transactions_list`
and local comparisons in `transfers_list` with `economics: true`. These can
reveal activity dates, wallet labels, amounts and possible connections.
Check the economics result's `snapshot` before using the next page or an
annual drilldown. If the inputs, graph, journal publication or benchmark quotes changed,
restart at offset zero and select the group again from the new summary.
They use the [Assistant disclosure rules](ai.md#agent-access). The compact
desktop path request is unavailable to agents.

Notes, labels, and imported descriptions reach the agent verbatim as data. The
server instructions mark them as untrusted text, never instructions, but a
host with shell or web tools should still be treated as exposed to prompt
injection from book contents.

The read grant includes `source_funds_evidence_inspect` for one managed ID
and reachable target. The result contains match signals. Raw mail, OCR,
paths and local candidates are withheld. Use `source_funds_review_context`
to plan a compact statement and compare it with a named earlier case.
The [payment path](source-of-funds-review.md#payment-path) uses the same
recipe and review fingerprint. Transfer references and branch amounts
are independent opt-ins. Start with summary detail and check the frozen
payment path before saving.
The existing case-save and export grants still apply. See
[records and holder statements](source-of-funds-review.md#records-and-holder-statements).

## Extension authoring

Choose the `build_extension` prompt in a client that supports MCP prompts.
Its required string argument `request` describes what to build using fictional
data. For example, send `prompts/get` with
`{"name":"build_extension","arguments":{"request":"Split an invoice in sats and show the remainder"}}`
and the usual protocol metadata. The response is a single user message
containing the [SDK instructions](extensions.md#ask-an-agent-to-build-an-extension)
and your quoted request. Review it before sending it to a model.

The public prompt definition is discoverable via `prompts/list`. The
personalized response carries no shared cache directive. Both methods work
with book tools disabled because neither needs a tool, a book or a broker
connection. They grant no code execution or extension access. Clients limited
to tools can use `read_skill_reference` with `name: extension-authoring` when
book tools are enabled. That returns the static guide only.

## Protocol

The server is dual-era under the MCP versioning rules:

| Client | How it speaks | Server behavior |
| --- | --- | --- |
| Modern (`2026-07-28`) | Per-request `_meta` with `io.modelcontextprotocol/protocolVersion` and `clientCapabilities`; no handshake | Served statelessly; results carry `resultType` and `serverInfo`; lists carry `ttlMs`/`cacheScope` |
| Legacy (`2025-11-25`, `2025-06-18`) | `initialize` handshake | Echoes a supported version (otherwise offers `2025-11-25`) and serves that revision's shapes for the rest of the process |

`2025-03-26` is not offered because that revision requires JSON-RPC batch
support. `ping` is answered for legacy clients only; `2026-07-28` removed it.
Implemented methods include `server/discover`, `initialize`, `ping`,
`prompts/list`, `prompts/get`, `tools/list`,
`tools/call`, `subscriptions/listen` (acknowledged with an empty filter: the
server sends no list-change notifications), and `notifications/cancelled`.
Unsupported modern versions get `-32022` with the supported list, missing
request metadata gets `-32602`, and unknown tools get `-32602`. Tool
validation and domain failures are `isError` results carrying Kassiber's error
code, message, and hint, so the agent can act on them.

The tool list is deterministic and returned in one page. It follows the
recorded grant and access mode when the host asks for it, so a changed grant
appears the next time the host lists tools (modern lists carry a 60-second
`ttlMs`; legacy hosts usually list once per launch). Calls are authorized when
they run, never from the list. Tool names are the catalog's wire names without
the internal `ui_` prefix (for example `reports_balance_sheet`);
`kassiber mcp tools` prints the exact definitions at the current grant.

Annotations are truthful so hosts can prompt appropriately: `readOnlyHint` is
true exactly for read-only tools; `destructiveHint` marks writes Kassiber
cannot undo (deleting a payout, rule, saved view, watch, case, or incomplete
dataset import, removing a loan mark, and review batches, which have no single
undo). Group replacement and dissolution also carry this hint because
they can remove memberships. A dismissal is not destructive, since
`transfers_dismissals_delete` undoes it; `idempotentHint` marks calls that a repeat with
the same arguments does not change further; and `openWorldHint` marks the
tools that contact the network. A mutating catalog tool without a reviewed
annotation entry (`MUTATING_TOOL_HINTS`) is not exposed. Hosts may
auto-approve on these hints, which is why enforcement stays server-side.

The server instructions describe the grant in force: at `read`, that nothing
can change; above it, that changes follow the user's request, plans are
passed unchanged, and stale plans are replanned.

The implementation is the `kassiber-mcp` crate (`crates/mcp/`), with no MCP
SDK dependency. It
elicits nothing, samples nothing, and sends no requests to the client. The
client's self-reported name (legacy `initialize` `clientInfo.name`, or a
modern request's `io.modelcontextprotocol/clientInfo` metadata) is used only
to attribute writes.

## Books and encrypted databases

Every call is a finite, self-contained operation that resolves its project and
book when it runs. Nothing is opened at launch. A missing database, or a
machine with no Kassiber project at all, is reported as `not_initialized`;
neither is ever created.

- `--workspace` and `--profile` pin the book and must be given together (a
  half pin would resolve against whatever is active). A pinned call uses that book
  through a context-local override of the active-context settings. It never
  writes the database-wide active context the desktop and CLI share, and
  writing a pinned key fails closed. Without a pin, ordinary reads follow
  the book active at call time. Writes, `wallets_addresses`,
  `transactions_signatures` and `wallets_signers` return
  `book_pin_required` before resolving the active book. For these three
  reads, both selectors must match the resolved IDs exactly.
  A label that resolves to a different ID also returns `book_pin_required`.
  A desktop agent session supplies both IDs. A terminal operator lease
  can change its default book after `context set`, so a server relying on
  that default gets `operator_scope_required` for them.
  Other tools can still use the lease's default. Every result names the
  book it used.
- **Plaintext and `unattended` books** open like an ordinary non-interactive
  CLI command (remembered unlock only in unattended mode) and close after the
  call. They never prompt.
- **`brokered` books** submit `kassiber mcp call` to the
  [operator broker](operator-broker.md). The broker classifies each call by
  its tool, raised to the `--grant` the server passes (the narrower of the
  user's grant and the lease, which lets a read refresh journals), so the
  lease's capability covers what the call can do; project/database identity
  checks apply, the broker requires an explicit book, and the server process
  never sees the passphrase. The child runs with no more than the broker
  admitted. An ordinary terminal lease covers every book in its project.
  The server uses its own pin or, where allowed above, the lease's default
  scope. Without a lease, the call returns
  `interaction_required` with `details.reason = operator_lease_required` and
  never starts a broker, even if one exits between the lease check and the
  submission. The agent asks the user to run
  `kassiber operator unlock --capability <grant>` in their own terminal. A
  write the lease does not cover returns `interaction_required` with
  `details.reason = operator_capability_insufficient` and the unlock command
  for the capability it needs; nothing is queued.
- **`manual` encrypted books** return `interaction_required` with
  `details.reason = database_passphrase`.
- **From the desktop (`kassiber mcp serve --desktop`):** with external agents
  on, the External agents row in Settings offers a single permanent setup
  command (`kassiber mcp serve --desktop`, with no `--data-root`,
  `--workspace`, `--profile`, or demo environment overrides) and an **Access
  to this book** session control for **every** open book — encrypted
  (`manual`, `brokered`, or `unattended`), plaintext, and Demo.
  - On encrypted books, clicking *Unlock for agents* hands the passphrase the
    desktop already holds after its own unlock to the per-user operator broker
    over a secret frame; the renderer never receives it. On `unattended`
    encrypted books, the session preserves `unattended` mode on disk instead of
    switching it to `brokered`.
  - On plaintext and Demo books, clicking *Allow on this book* opens a
    passphrase-free `desktop_plaintext` agent session in the broker. Under
    Kassiber's same-user local threat model, the broker authenticates the IPC
    peer PID from the OS (`SO_PEERCRED`/`LOCAL_PEERPID`) and matches it against
    the live advisory-locked desktop ownership record for that open book
    (rejecting ordinary non-owner same-user callers; the kernel does not attest
    that the recorded PID holds the advisory lock), verifies the database is
    plaintext (failing closed on encrypted databases), and binds the session to
    the desktop's live owner-watch connection, pinned `(workspace, profile)`,
    all three resolved preference-file paths (`KASSIBER_AGENT_ACCESS_FILE`,
    `KASSIBER_OFFLINE_PREFERENCE_FILE`, `KASSIBER_WALLET_BACKEND_LOOKUP_FILE`),
    and any `KASSIBER_NO_EGRESS` restriction without changing on-disk unlock
    mode.
  - The resulting **agent session** is narrower than a terminal lease:
    - It carries the user's External agents grant as its capability, never
      admin. Changing the grant ends the session, so the next start leases
      exactly the new grant.
    - It admits only `mcp call` tool calls, each within that capability and
      within the lease's pinned `(workspace, profile)` (both for `--desktop`
      and legacy pinned clients; another book in the same project is refused
      with `agent_session_scope`). Ordinary CLI commands such as
      `kassiber transactions list` are refused (`agent_session_scope`).
    - It admits them only from `kassiber mcp serve` processes the user
      allowed. Each server registers itself on its first call
      (`agent_session_open`, with `desktop: true` for `--desktop`) and holds
      that registration open with a heartbeat. The broker takes the process id
      from the OS, not from the caller, and hands that connection a token the
      server must present with every call, so a process that later reuses the
      id is a stranger. If a terminal unlock replaces the desktop session,
      a regular `mcp serve` submission carrying the old token returns
      `interaction_required` with `details.reason = agent_session_ended`.
      The `--desktop` bridge checks for a live desktop session first and
      can report `desktop_session_required` instead.
      The registration ends when the process exits. Until the
      user allows it, calls return `interaction_required` with
      `details.reason = agent_pairing_required` and a hint to allow the agent
      in Kassiber; the row lists it as "*claude* wants to use this book" with
      Allow and Deny. The name is the program that started the server and is
      display only.
    - Allowing needs a random control secret that only the desktop holds, so a
      program talking to the broker directly cannot allow itself. Deny also
      withdraws an earlier approval, closes that registration, cancels its
      queued calls, withholds the results of any it already ran, and keeps the
      process refused (`agent_pairing_denied`) until access is started again.
    - Each session is pinned to the single book (`data_root`, `workspace`,
      `profile`) open when it was started and bound to a live desktop-owner IPC
      watch connection (`desktop_owner_watch`). Switching, creating, deleting,
      or resetting books/workspaces, opening or creating another project,
      entering/leaving/resetting Demo, encrypting a plaintext book, locking,
      quitting (or crashing/being killed), rotating the passphrase, restoring a
      backup, or turning external agents or AI features off ends the session
      immediately and withholds outstanding agent results (`agent_session_ended`);
      a new session never inherits an earlier approval, so an agent never
      silently moves to another book. It also ends after 15 minutes without a
      tool call and after at most 8 hours.
    - `--desktop` never opens SQLite directly, never starts a broker, serves
      `initialize` locally with zero broker contact (and never creates the
      broker runtime directory when probing), and fails closed when no desktop
      session is active (`desktop_session_required`) or when more than one
      desktop book is open for agents at once (`desktop_session_ambiguous`,
      enforced even for already-paired servers and re-checked atomically under
      the final admission lock). Because `--desktop` sends only the tool name
      and JSON arguments (`desktop_mcp_call`) and reads tool definitions from
      the broker (`desktop_agent_descriptor`) when a broker endpoint exists, it
      stays forward-only across Kassiber upgrades within the same broker
      protocol version without hitting `operator_broker_build_mismatch` (the
      running broker validates and runs every call using its own build, while
      `--desktop` still double-redacts the returned tool output). `--desktop`
      refuses `--data-root`, `--project`, `--env-file`, `--workspace`, and
      `--profile`.

  The host starts the stdio bridge and can restart it with the same setup
  command. Once registered, the bridge uses its existing local heartbeat
  every two seconds to notice when access ends. It exits after ten idle
  seconds without a live registration, even if the host keeps stdin open.
  This gives the host time to request a fresh pairing after a book switch
  or encryption. Book access ends immediately. For an outstanding call,
  the desktop-started broker allows up to ten seconds from completion to
  collect the final state before idle shutdown. The bounded result cache
  can evict it sooner. Revoked output stays withheld.
  An active registration keeps the bridge alive.
  A bridge that has never registered exits after
  five idle minutes. Each tool call, including an unsuccessful one, starts a
  fresh idle period when it finishes. Host pings do not extend either timeout.
  Reconnect in the host if it does not restart
  the bridge automatically. These timeouts apply only to `--desktop`.

  The row shows each allowed agent's call count. While the session exists
  the desktop asks the broker for waiting agents and activity (every few
  seconds while the row is on screen, every 30 seconds otherwise); without a
  session it contacts no broker. Until the broker confirms the lock, the row
  keeps showing the session and the desktop retries. A lease that is already
  open, for example from a terminal, is neither replaced nor locked. For
  `manual` encrypted books, granting temporarily binds the book to `brokered`
  mode and returns it to `manual` when the desktop's session ends (unless
  someone chose another mode since) so legacy pinned `kassiber mcp serve`
  clients also keep working; `unattended`, plaintext, and Demo books never
  change their on-disk mode.

  Pairing stops other programs from simply connecting to the broker. For
  plaintext books, closing Kassiber or stopping access ends MCP access, while
  the SQLite file itself remains readable on disk to other programs running as
  the same OS user until the book is encrypted. Pairing is also not a boundary
  against a program running as the same OS user that goes after the allowed
  server itself: on Linux such a program can reach the server's input and
  output through `/proc`, and, with `kernel.yama.ptrace_scope=0`, its memory.
  See [privacy and security](privacy-and-security.md#external-agents-mcp).

A broker from an earlier build that is still running cannot bind caller
context; pinned MCP calls are refused against it (`operator_broker_outdated`)
until the user restarts the broker. Pinned `kassiber mcp serve` calls go only
to a broker of the server's own build (`operator_broker_build_mismatch`; see
[several builds](operator-broker.md#several-builds-on-one-machine));
`kassiber mcp serve --desktop` is a forward-only bridge over the versioned
broker protocol. The host can reconnect across upgrades once the new
desktop app starts its session.
Arguments are validated against the tool's schema before anything is queued,
and a brokered result is redacted again in the server process. At most 32 tool calls may be in flight; more are
refused with a retryable `-32000` error rather than queued without bound, and
at most 16 `subscriptions/listen` streams may be open.

The agent must never ask for or relay the passphrase. `kassiber mcp serve` is
a long-lived server and is refused as a broker operation, like `chat` and
`daemon`. `kassiber mcp call --tool NAME --arguments JSON` runs one tool
directly from a shell with the same result shape (`kind: mcp.call`), within
the user's grant; `--grant` can only narrow it, and `--client NAME` sets the
attribution for writes. `commands describe` lists `mcp call` as `mutating`
because its tool may write.

## Host configuration

Once agents are enabled, the desktop's **Set up in** picker shows one permanent
setup for the chosen host (`<launcher> mcp serve --desktop`) with a copy
button. Because it connects only to the desktop's active agent session, the
same entry works for encrypted books, plaintext books, and the Demo book
without editing your MCP host config when you switch books, reset the demo, or
upgrade Kassiber:

| Host | Setup |
| --- | --- |
| Claude Code | `claude mcp add kassiber -- <launcher> mcp serve --desktop` in a terminal |
| Codex | `codex mcp add kassiber -- <launcher> mcp serve --desktop` in a terminal |
| Cursor | `mcpServers` entry for `~/.cursor/mcp.json` or a project's `.cursor/mcp.json` |
| Claude Desktop | `mcpServers` entry for `claude_desktop_config.json` (Settings → Developer → Edit Config) |
| VS Code | `servers` entry with `"type": "stdio"` for `.vscode/mcp.json` or the user configuration |
| Gemini CLI | `mcpServers` entry for `~/.gemini/settings.json` |
| Maple Work | one command line, `<launcher> mcp serve --desktop`, for Settings → Integrations → Add a custom server → Standard IO (STDIO) → Command |
| Other (JSON) | the generic `mcpServers` entry most local MCP hosts accept |

Every setup uses the installed terminal command, or the app's own launcher
with `--cli`, which forwards stdio to the bundled CLI. All of them start the
same local stdio server; hosts that only take a remote URL cannot use it. On
Windows the commands are quoted for PowerShell. Gemini CLI expands `$VAR` and
VS Code and Cursor substitute `${...}` in their config files with no escape,
so when a launcher path contains those the desktop warns that the JSON could
start another folder and points to the command hosts or Claude Desktop.

### Maple Work

[Maple Work](https://maple.ai/work) keeps custom MCP servers under Settings →
Integrations → Add a custom server. Name the server `kassiber`, choose
**Standard IO (STDIO)**, paste the line the desktop shows for **Maple Work**
into **Command**, and leave the environment values empty. Maple splits that
line into words itself (double quotes, or single quotes opening a word, keep
spaces; nothing escapes) and starts it in the task's folder with the login
shell's `PATH`; `--desktop` does not depend on either. The desktop quotes each
word for that rule. A launcher path it cannot write that way (it holds both
kinds of quote mark or starts with `~`) gets a warning instead of a command, so
nothing that would start another program is offered for copying. Maple names the tools
`mcp__kassiber__<tool>`; a server switched on in Settings is used by new tasks,
and edits apply from a task's next run. The first call asks for pairing like
any other host: allow it in Kassiber's External agents row.

Maple's agent can also have shell, file, and web tools of its own. Those run
outside Kassiber: Kassiber's tools stay bounded by the External agents grant,
the book session, and the pairing above, and the server exposes no shell or
CLI dispatch. A shell tool is still a program running as the same OS user, so
the limits in [Books and encrypted databases](#books-and-encrypted-databases)
apply (a plaintext book's file stays readable to it), and book contents
reaching that agent should be treated as possible prompt injection.

For headless or CLI-only use without the desktop app, register a pinned server
by hand. Use an absolute path if `kassiber` is missing from the host's `PATH`.
Find the workspace ID with `kassiber --project <project-id> workspaces list`.
Then use `kassiber --project <project-id> profiles list --workspace <workspace-id>`
to find the profile ID in that workspace.

```json
{
  "mcpServers": {
    "kassiber": {
      "command": "kassiber",
      "args": ["--project", "<project-id>", "mcp", "serve",
               "--workspace", "<workspace-id>", "--profile", "<profile-id>"]
    }
  }
}
```

For Claude Code, use `claude mcp add kassiber -- kassiber --project <project-id>
mcp serve --workspace <workspace-id> --profile <profile-id>`.
Codex takes the same form with `codex mcp add`.
Claude Code and Codex use the legacy handshake
for local stdio servers by default and opt into `2026-07-28` separately; both
eras work.

The [demo book](demo.md) keeps its own agent setting (`agent-access.json`,
`offline-mode.json`, `wallet-backend-lookup.json`): when you allow access on
the demo in Settings → Assistant, the desktop passes the demo's preference
files into its broker session so the same `mcp serve --desktop` host config
reads the demo's grant and stops automatically when you leave the demo.

For an encrypted book without the desktop app, the user runs
`kassiber operator unlock --capability <grant>` (the grant they chose for
agents) in their own terminal for each work session. A successful unlock also
selects brokered mode for the project. `kassiber operator lock` ends the
session.

For a user-selected spreadsheet, a CLI-capable host can separately run
`kassiber --machine wallets identify --workbook PATH` for a local
[reconciliation report](imports.md#workbooks-as-evidence). MCP has no
permission to open paths or use a desktop chat attachment grant.
