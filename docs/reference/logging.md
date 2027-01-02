# Logging and diagnostics — RAM-only by design

Kassiber's logs never touch disk on their own. A persistent log file under
the data root would be a forensic artifact of financial activity that
outlives every redaction choice made in the UI, so the entire observability
surface lives in bounded in-memory buffers and reaches disk only when the
user explicitly exports it.

The OpenCode 2 adapter installs null-device symlinks for the CLI's automatic
log files before launching it, including version checks, and verifies the sink
again before sending credentials or prompts. Its stdout/stderr diagnostics are
drained without retention. Stable POSIX builds are supported; Windows and
unaudited channel builds fail closed because the same discard guarantee is
not available. Native provider session storage is a separate boundary described
in [AI](ai.md#provider-setup); ordinary OpenCode sessions still persist there.

The guiding principle:

> **Capture everything into RAM, strip wallet/credential material before it
> ever enters a buffer, and let the user decide — per export, per tier —
> what leaves the process.**

## The process-local buffers

| Buffer | Lives in | Bound | Survives |
| --- | --- | --- | --- |
| Daemon ring ([`crates/daemon/src/diagnostics.rs`](../../crates/daemon/src/diagnostics.rs)) | `kassiber daemon` process | 5,000 records / 4 MiB | the app's screens coming and going |
| Operator ring ([`crates/operator/src/telemetry.rs`](../../crates/operator/src/telemetry.rs)) | Per-login-user broker process | 1,000 records | individual CLI/agent exits only |
| Desktop supervisor stderr tail + lifecycle ring ([`crates/kassiber-desktop/src/daemon.rs`](../../crates/kassiber-desktop/src/daemon.rs)) and log store ([`reports/diag/logstore.rs`](../../crates/kassiber-desktop/src/reports/diag/logstore.rs)) | desktop app process | 16 KiB tail, 64 lifecycle records; 10,000 records / 4 MiB | daemon crashes and restarts |

The desktop's log store is the merge point for desktop-owned buffers. While
the Logs screen is open (catching up on entry), the app polls
`ui.logs.snapshot` (a pre-unlock daemon kind — it works while the database
is locked, which is exactly when you need it), and it folds new supervisor
lifecycle records in as they arrive, with `daemon-*` / `super-*` record ids.
The Logs page, exports, and support bundles therefore see one merged stream:
daemon request logs, sanitized panic messages, supervisor lifecycle
events (spawn/exit/kill with the dying daemon's redacted stderr tail), and
the app's own daemon transport records.

The operator ring is intentionally not merged into the desktop's log store. It is
process-local security telemetry for the terminal broker, disappears with that
broker, and has no durable or desktop export path.

A hard crash of the whole app loses the buffers. That is the accepted
price of RAM-only; the supervisor preserving the daemon's stderr tail
across daemon restarts covers the common case (the daemon died, the
shell survived). Note that "RAM-only" is a policy about what Kassiber
writes, not a physical guarantee — swap files and OS crash dumps can still
page buffer contents to disk. Key material is protected against that by
the insert-time secret floor below, not by pretending RAM is hermetic.

## Egress auditor

The desktop Egress screen is backed by a separate RAM-only ring in
the process-wide `kassiber-net` ledger
([`crates/net/src/ledger.rs`](../../crates/net/src/ledger.rs)), exposed via
`ui.egress.snapshot`. It records outbound metadata only: subsystem, host,
port, operation, method, proxy flag, and outbound byte count. It deliberately
drops paths, query strings, request bodies, headers, tokens, descriptors, and
AI prompts before insert.

`ui.egress.snapshot` is pre-unlock-safe like `ui.logs.snapshot`; before the
database is unlocked it returns captured rows and the SQLCipher header proof
while marking allowlist matching incomplete. After unlock, rows are annotated
against configured backend hosts, configured AI provider hosts, and built-in
price-provider hosts. The desktop table rows are expandable, but the expanded
view still shows only the stored metadata and a copy of the stored record. It
does not reconstruct raw paths, query values, bodies, headers, credentials,
descriptors, or AI prompts because those fields were discarded before the RAM
buffer. The `update` subsystem appears in the summary. Release checks and
explicit package downloads run in separate CLI processes with their own
in-memory ledgers, so the daemon's count excludes them. The auditor never opens sockets
itself, so it must not become a health checker or background probe.

## Two-stage redaction

**Secret floor — applied at insert, in every buffer.** Seed phrases,
extended private/public keys, descriptors, Silent Payments `sp()` / `spscan` /
`spspend` material, BDK/LWK observer blobs or opaque store values, API keys,
bearer tokens, and passphrase assignments. These are scrubbed by
`kassiber_envelope::redaction` (the backend, and the desktop app, which
compiles the same source through
[`secret_floor.rs`](../../crates/kassiber-desktop/src/secret_floor.rs) and adds
its own extra patterns after it in `reports/diag/redact.rs`) before a record
is stored, so this material never exists in any buffer and
cannot leak through later code paths, exports, or memory dumps.

The backend and desktop floors also scrub `rpcpassword`, `rpcauth`, `password`,
`macaroon`, `cookie`, `secret_key` and `private_key` assignments. Their shared
scanners handle key-based secrets before URL userinfo, including escaped and
truncated diagnostics. Exact examples live in
`tests/fixtures/secret_redaction_cases.json`; six seeded generators
each add 100,000 compositions with secret-fragment and non-secret preservation
checks. Nostr `nsec` private keys also pass through the key-material backstop.
See [the scanner design and limits](#free-text-credential-scanner-and-limits)
for encoding support, ambiguous URL text and prose-safe flag handling.

The backend and the desktop supervisor share one Rust implementation: see
[the Rust floor](#rust-mirror).

**Operational redaction — applied at render/export time.** Amounts,
addresses, txids, paths, URLs, labels. The Logs page renders redacted by
default with a time-bounded raw view; exports choose `high_signal`
(operational data readable, for the maintainer or a trusted debugging
session) or `public_safe` (operational data masked, for public bug
reports). Because operational redaction is a view concern, the raw-view
window and the two export tiers all work from the same captured records.

**Txids and amounts are the exception — pseudonymized in *both* tiers, never
raw.** They are the wallet fingerprint: a single txid or amount in a bundle
handed to an AI debugging session (the common workflow after a test sync
against a real wallet) ties the log back to a real wallet on a block
explorer. So instead of "readable in high_signal" they are always replaced
with a pseudonym — a txid becomes `txid#<fnv>` and an amount becomes
`amount#<salted-fnv>`. Txids stay deterministic across the Rust/TS
boundary so transaction correlation survives. Amounts are salted per runtime so
low-entropy values like `2500 sats` cannot be recovered by enumerating likely
amounts against a public token; the same amount still correlates within the
same redaction runtime. `high_signal` additionally appends a coarse
order-of-magnitude bucket to amounts (`amount#a1b2 (~0.01 BTC)`) for
sat/msat-scale and fee-plausibility debugging; `public_safe` drops the
magnitude. Addresses, paths, URLs and labels stay readable in `high_signal` as
before. The only place a raw txid/amount can still reach disk is the explicitly
watermarked, confirm-gated raw export (`redacted: false`). Market *rates*
(`BTC/EUR 64000.12`) are public data, not the user's amount, and stay readable
in `high_signal`.

The pseudonymizers live in the desktop's
[`reports/diag/redact.rs`](../../crates/kassiber-desktop/src/reports/diag/redact.rs)
(`pseudo_txid` / `pseudo_amount`) and in `redact_operational_text` /
`redact_operational_value`
([`kassiber_envelope::redaction`](../../crates/envelope/src/redaction.rs)). The backend copy runs
inside `sanitize_traceback_text` (so ring tracebacks, `error.debug` and the CLI
`--debug` envelope are covered), over structured `error.details` at the daemon
error-envelope boundary (`redact_operational_value`, symmetric with the
secret-*key* scrub), and on the freshness disk write / UI snapshot — the
egresses that do not pass through the desktop's log views (a backend exception's
`details` can carry a node `stderr` blob or `response_preview` with txids).

Complete UUID-shaped tokens (8-4-4-4-12 hex digits) and 32-hex IDs are
excluded from both free-text amount passes, including keyed sat values and
currency-symbol matches. Matching is case-insensitive and requires token
boundaries (no adjacent ASCII letters, digits, underscores or hyphens). Partial
UUID lookalikes are not exempt. The txid pass still runs first and is unchanged.
Only the ID's own characters are shielded: a comma or decimal point followed
by a separate amount is still redacted even when the ID ends entirely in
digits. Runtime amount salts remain private and random.

Prefer typed fields over free text when adding log producers: a field
typed `address`/`txid`/`path` is masked by type at render time, while free
text relies on the regex backstop, which is best-effort. Keyed/glued sat
amounts (`amount_sat=50000`, `fee_msat: 100000`, `"value_sats":123`) are caught
by an identifier-aware detector, but a *free-standing* unit-less integer
(e.g. `amount 12345678` with no adjacent or glued `sats`/`BTC`) cannot be
auto-detected — emit it as a typed `amount` field, not interpolated into a
message.

## What gets captured

- **Daemon requests** — every JSONL request logs start/finish/duration/
  outcome at debug level (errors at warning/error) under
  `kassiber.daemon.request`, with the `request_id` stamped on each record,
  including records from the sync workers. `ui.logs.snapshot`
  itself is exempt so polling does not feed the ring it reads.
- **No stderr logging** — log records go only to the ring. The one stderr
  write is a single line when a request handler panics, which the supervisor's
  redacted stderr tail keeps.
- **Background workers** — the freshness worker and AI chat worker stamp
  their own correlation ids; their failures are logged to the ring in
  addition to the envelopes they already emit.
- **Handled freshness failures** — a failed/deferred job logs its categorical
  job type, last recognized processing phase, allowlisted error code, and known
  exception class, with the request correlation id. Known SQLite error names
  and observer-conflict kinds provide additional discriminators. These records
  omit source labels, wallet identities, exception messages, and arbitrary
  exception details. Unrecognized codes use `freshness_job_failed` in the log;
  the scoped job result retains its original code for UI inspection. Cached batch
  failures use `batch_prefetch`: shared batch progress cannot establish which
  wallet was in its last reported decode phase.
  A completed refresh request also logs categorical job counts, distinguishing
  selected, attempted, deferred, cancelled and failed jobs without result blobs.
- **Failed assistant and MCP tool calls** — see
  [AI tool failures](#ai-tool-failures).
- **Operator broker** — unlock, lock, expiry, rejection, queue admission,
  dispatch, cancellation, and crash/result-unknown state enter only the
  broker's bounded RAM ring. Fields contain opaque project ids, exact
  capability/command codes, and categorical auth methods; they omit raw argv,
  paths, endpoints, credentials, and secret frames. The ring dies with the
  broker and has no generic export or durable activity table.
- **Desktop app** — daemon transport round-trips ("Daemon invoke finished",
  derived from the app's request timings) and supervisor lifecycle events.
- **Desktop Touch ID** — warnings under module `touch-id` when the native
  Touch ID or Keychain step fails: a rejected unlock (the lock screen only says
  it failed), a Touch ID enrollment Setup asked for but could not save, and a
  credential that could not follow migrated books. The text is the system's
  error message past the secret floor; never a passphrase.

## AI tool failures

An assistant or MCP tool call that fails becomes one structured record in
a process-wide, bounded RAM store
([`crates/ai/src/failures.rs`](../../crates/ai/src/failures.rs), 256
records). This includes MCP refusals that happen before the executor runs:
an unknown tool, the grant, a missing pin, a stale analysis index. Calls the
user denied, let time out or cancelled are decisions, not failures, and are
not recorded.

Reads made solely for a terminal local calculation stay out of this store.
Their failure details must stay on the device even if a later request in
the same chat asks for recent failures.

A `ui.review.plan` preview that answers but would not resolve what it
targets is recorded too. Its operations leave a transaction they name
quarantined, or quarantine a row that was not quarantined before. A
component leg names its row as `transaction`. A target that only the plan
would hold counts as a new row, not as still held. A plan's effects list at
most 100 held rows. When the before-list is cut, new rows are not named;
when either list is cut, the record says `sample_truncated`, and a target
listed past the cut is not seen.

A record holds:

- the tool's catalog name, kind class and caller (`chat`, `auto_read`,
  `mcp`, `direct`);
- the argument **key paths** (`operations[].transaction_id`), never a value.
  A key that is not identifier-shaped, or that the secret floor would mask,
  is shown as `[key]`. The walk stops at 48 paths or 4,096 nodes, and it runs
  before the store's lock is taken;
- the error code and hint, through the secret floor;
- the error details' **id-level fields** only:
  - codes, rules, states, reasons;
  - transaction, component, gap, pair, issue and case ids;
  - input versions;
  - `*_msat` and `*_count` numbers, such as a custody compiler rule's
    amounts.

  An activation refusal's per-issue `issues[].code` (the custody compiler
  rule) stays. Each string must be identifier-shaped, and a string the
  caller itself sent is dropped, even when identifier-shaped. Echoed argument
  values (a rejected tag or transaction id, a missing component id, unknown
  keys, a transaction reference), wallet labels of ambiguous matches and
  another book's ids are dropped. What remains passes the
  assistant's result redaction and the secret floor, and is capped at 4,000
  characters of compact JSON (`details_truncated` beyond that);
- a `trace_id`.

It never holds a prompt, a model answer or an argument value.

Each record gets its own `trace_id`, built from the record's process-unique
id. Two failed calls that share a provider call id therefore never share a
trace. The same id appears:

- on the failed `ai.chat.tool_result` record;
- in the model's copy of the result;
- in an MCP error's `details.trace_id`;
- on the log record.

That log record also carries the turn's `request_id`, so the chat turn, the
daemon request and the log record can be matched.

The store keeps each record's book (data root, workspace and profile), the
chat turn's internal identity and the saved session. It uses them only to
filter what a reader may see. The turn identity is issued per turn by the
process and never reused. A caller-chosen request id decides nothing. The
desktop daemon mirrors its own data root's records into its log ring as
`kassiber.ai.failure` records. They appear on the Logs page and in the support
bundle like any other ring record. Their fields are all text: the book is a
`book#…` pseudonym, and export tiers pseudonymize the amounts in `details`.
Their timestamp is when the failure was recorded, not when the request loop
copied it. The turn's request id on them passes the secret floor.
Nothing is written to disk. As with every other record, an export stays an
explicit user action.

The store is per process. An MCP call that the operator broker runs in a
child process records the failure in that child, so the record is gone when
the call ends. This applies to a paired desktop call and to
`mcp serve --desktop`. Such failures do not reach the desktop's Logs page or
support bundle. Carrying them over needs a reviewed broker-to-desktop channel
(see TODO.md).

`ui_diagnostics_recent_failures` (see [AI](ai.md#diagnosing-failed-tool-calls))
reads the store back. It shows only records of the open book, and within
that book only:

- for a chat, the records of the same chat session, or of the current turn
  before a new chat has an id;
- for MCP, the server's own records.

Another book's or another session's records never reach it.

## Tracebacks in error envelopes

`internal_error` envelopes carry a sanitized `error.debug` string: paths
relativized (never absolute, never containing the home directory),
secret-floor scrubbed, length-capped (`sanitize_traceback_text`). The
[diagnostic contract](rust-shell.md#diagnostics-service-slice-r5)
uses an empty string when no bounded native frames are available. For
[configuration-hygiene corrupt-marker daemon errors](rust-shell.md#corrupt-marker-daemon-diagnostics-r5-privacy-continuation),
that string is present with or without global `--debug`. Typed refusals
retain null. Stack frames and their paths are never fabricated or serialized.

The AI surface never sees `error.debug`. Error envelopes are not embedded
in provider-bound content today, and `redact_tool_arguments`
([`crates/ai/src/redact.rs`](../../crates/ai/src/redact.rs)) drops `debug` keys
outright as the standing belt-and-suspenders, mirroring the Tier-3
redaction pattern from [lightning-opsec.md](lightning-opsec.md). Log text
shown to or read by an AI assistant must be treated as untrusted data —
log messages can embed remotely influenced strings (server banners, error
bodies).

## What reaches disk, and when

Only user-initiated actions: the Logs page export (`.md`/`.log`/`.jsonl`,
watermarked when raw), the support bundle (redaction report + failure
context), `kassiber diagnostics`, and an encrypted
[replay bundle](replay-bundle.md) the user exports with a passphrase (it holds
accounting inputs and outputs, not logs). The journal reproducibility check
writes nothing. RP2, whose import writes a file log, was only a
test oracle; nothing in the product or the tests runs it now (its outputs are
frozen goldens).

An always-on log file is a rejected design. If session recording to disk
is ever added, it must be opt-in, visibly active, tier-redacted at write
time, and deleted on toggle-off by default.

## Free-text credential scanner and limits

Redaction fails closed: when a credential's extent is ambiguous, mask more.
Losing a following flag name, query parameter, hostname or malformed record tail
is acceptable; exposing part of a credential is not. Ordinary prose words are
the exception, so help text remains readable. Producers must use typed secret
fields rather than rely on inference from arbitrary text.

The backend (and the desktop, which compiles the same source) runs forward
scanners before the remaining key/descriptor backstops. Each scanner (URL userinfo, schemeless userinfo, XML,
name/value pairs, command flags and key assignments) reports spans in the
original text, over both the raw text and the decoded view. Their union is
masked; overlapping spans merge into one `[redacted]`. One detector therefore
cannot erase the context another needs, and a URL scan cannot swallow a later
secret key and expose the part of its value after `@`.
The keyed pass also retains URL credential context across malformed slashes and
whitespace, so masking a keyed value cannot erase the terminator and expose its
surrounding username. Complete endpoints and clear quoted record boundaries with
literal delimiters end that context; numeric URL ports remain readable. Encoded
quotes and record-like text inside malformed userinfo cannot establish a boundary.
Secret names are matched word by word, never as raw substrings. Identifiers
split on separators, camelCase and digit-to-letter boundaries. A concatenated
part that segments entirely into known secret and qualifier words is read as
those words (`rpcpassword`, `PGPASSWORD`, `dbprivkeyraw`, `masterseedwords`,
`BTCPAYPWD`). A part that does not segment fails closed: it is secret when it
contains a secret word or compound outside a listed ordinary word, whatever
unknown prefix or suffix surrounds it (`krakenpassword`, `btcpass`, `hdseed`,
`nodewif`, `lnrune`, `cardpin`, `smsotp`, `passwordbackup`, `PASSWORDconfirm`,
`tokenstring`, `macaroonhexstring`, `seedbackup`, `rpcpasswordish`). The
ordinary list is explicit: `bypass`, `compass`, `encompass`, `surpass`,
`trespass`, `overpass`, `underpass`, `passable`, `passage`, `passed`,
`passenger`, `passerby`, `passing`, `passive`, `passover`, `passport`,
`passthrough`, `passwordless`, `dnsseed`, `seednode`, `seeded`, `seeder`,
`prune`, `spin`, `swift`, `wifi`, and the stems `tokeniz` (`tokenizer`,
`tokenized`) and `secretar` (`secretary`). An ordinary word counts only at the
start of the part or after known qualifier words (`mytokenizer`), so
`ftprune` (`ftp` + `rune`) and `autoprune` are secret. Case runs are hints:
`rpcSECRETkeyOLD` and `myPASSWORDbackup` are also read concatenated. So
`prune`, `pruneheight`, `dnsseed`, `seednode`, `seeders`, `passed`,
`bypass_cache`, `passive`, `wifi`, `tokenizer`, `spinner` and `sighash` stay
ordinary vocabulary. Adjacent words form the explicit compounds
`access key`, `api key`, `auth key`, `hmac key`, `private key`, `secret key`,
`subscription key`, `seed words`, `recovery phrase`, `recovery code`,
`backup code`, `session id`, `pin code`, `otp code`, `totp code`, `mfa code`,
`2fa code`, `verification code` and the Silent Payments names, with their
plurals (`backup_codes`, `recoverycodes`). `passwd`, `pwd`, `passcode`,
`credential`, `bearer`, `jwt`, `session`, `sessid` (`PHPSESSID`), `sid`,
`sig`, `sign` (`CB-ACCESS-SIGN`, `API-Sign`, `X-BAPI-SIGN`), `signature`
(`X-Amz-Signature`), `mfa`, `twofa`/`2fa` and a `?key=`/`&key=` query
parameter are aliases. `user`, `auth`, `jwt`, `session`, `sid`, `sig`, `sign`
and `signature` must be a whole identifier part, and `pw`, `pin`, `otp`,
`totp`, `mfa`, `twofa` and `sign` the final word, optionally followed only by
the modifiers `old`, `new`, `backup`, `confirm`, `repeat`, `copy`, `value`,
`hex`, `raw`, `enc`, `encoded` and `plain` (`db_pw`, `pwold`, `pin_new`; not
`spinner`, `pw_hash`, `mfa_method` or `X-BAPI-SIGN-TYPE`). A spaced name such
as `api key:`, `PIN code:` or `"Secret Key":` is secret when the second word
changes the first word's meaning; `user name:`, `token count:` and
`see details:` are not.
Metadata suffixes `-file`, `-path`, `-fd`, `-stdin`, `_hint`, `_statistics`,
`_enabled` and `_disabled` do not become inline secret values, including in
concatenated forms such as `rpccookiefile` and `macaroonpath`.

An integer, decimal or boolean after a count-shaped name (a plural such as
`max_tokens`, `descriptors` or the compound `disable_private_keys`, or a
`count`, `max`, `min`, `limit`, `length`, `len`, `size` or `ttl` word) is
metadata and stays readable when it is the whole value: only whitespace
follows through the end of its line and any continuation, closers and a
record boundary (`,`/`;` before a quoted key, whitespace or prose), or, in a
command flag or a recognized command line, whitespace before a known flag or
a `name=` argument. So `bitcoin-cli -named createwallet wallet_name=cold
descriptors=true disable_private_keys=true blank=true` stays readable, while
`tokens=5 remaining`, `descriptors=true Pw9Leak` and `token_ttl=3600 Pw9Leak`
are masked; `num` is not a count word and `password=true` is a password.
A JSON literal closed by `}`, `]` or `)` ends at that closer even when an
indented line follows (`{"pin": 7368}` then `  next=1` keeps `next=1`); a bare
literal still owns its indented continuation. After a quoted JSON or `repr()` key,
`null`, booleans (`None`, `True`, `False`), sampling `seed` numbers, numeric
counts and a flat object of numeric members (`"prompt_tokens_details":
{"cached_tokens": 0}`) stay readable, so redacted provider error bodies still
parse; any other JSON literal is masked on its own (`{"pin":[redacted],…}`).
A string value never stays readable. Assignments accept `=`, `:`, `=>`, `:=`, `->` and repeated/spaced
`=` operators. Unquoted `&` and `|` remain part of an ambiguous value, including
query tails. Cookie/cookies assignments, objects, headers and curl `-b` lose all
cookie pairs; authorization and cookie headers include indented continuations.
The short `-u` and `-b` forms also work without a command prefix. A bare flag
can consume a value on the next line; trailing flags in help prose cannot.

The short aliases `pass`, `user` and `auth` are credential-bearing after a glued
colon, in assignments and command flags, and in prefixed/list/comment contexts.
Only a spaced colon followed by recognized ordinary user/status prose is exempt
(for example `user: alice logged in`, `auth: ok`, or `tests pass: 12`). A lowercase
password such as `pass: correcthorse` remains secret. The XML equivalents
`<user>alice</user>` and `<auth>required</auth>` require the whole value to match
the prose exception. Every exception applies only when it is the entire value,
including indented continuation lines: `user: alice Pw9Leak`,
`password: none Pw9Leak`, `--password the Pw9Leak` and `--seed-words 24 Pw9Leak`
are masked. `credentials` remains a secret alias. Colon status literals `none`,
`expired` and `(not set)` remain readable on their own; `=` assignments are
secret-bearing.

One exception sits before the scanner, in `sanitize_traceback_text` (`kassiber_envelope::redaction`): the macOS Touch ID helper
reports failures as `kassiber native auth: <text>`, which reads as an
`auth: <secret>` pair. When the whole message is that prefix followed by one
of the helper's fixed texts (`NATIVE_AUTH_ERROR_MESSAGES`), or by one of four
texts that end in an OSStatus number (`NATIVE_AUTH_ERROR_STATUS_TEMPLATES`, at
most ten ASCII digits with an optional minus), it passes unchanged. Anything
else after `auth:`, including a known text with more appended, stays redacted.
Both runtimes share the vectors in
`crates/envelope/tests/data/native_auth_errors.json`, and a test checks that
every allowlisted text is still one the helper source can print.

An unquoted value after a secret key is masked through the end of its line and
any following lines indented deeper than that line's own indent (past YAML
`- ` markers), so multi-word passphrases, shell `\` continuations and a stray
quote inside the value (`password=x" Pw9Leak`) cannot expose later words. Every
later secret key on the masked line still establishes its own block, quoted
value or continuation (`rpcpassword=x macaroon: |`). A value ends earlier only
when its end is unambiguous: a closing quote, a JSON literal after a quoted
key, or, for a command flag or a key inside a recognized command line,
whitespace followed by a known flag: a long `--flag`, a `-name=` assignment, a
letter flag before a `NAME=` argument (`docker run -e NETWORK=mainnet`), `-h`
or one of Bitcoin Core's argument-free options such as `-named`, `-txindex`,
`-regtest` or `-daemon`, optionally negated with `-no` (`-rpcpassword=x
-prune=550` keeps `-prune=550`). Any other word beginning with `-` is
passphrase data: `--passphrase correct -horse battery` and
`cmd --token Pw9 -v Leak` mask through the line. Losing the rest of a line
otherwise, such as a following `other=public` pair or a positional argument,
is the deliberate cost.

XML scanning covers namespaces, opening-tag attributes, key/value attributes
such as `<add key="Password" value="…"/>`, unquoted attributes,
`<input type=password value=…>`, `<meta name="csrf-token" content="…">`, plist
`<key>password</key><string>…</string>` pairs and named parameter contents.
Name/value records such as Kubernetes `name: X_PASSWORD` / `value: …` (separated
by any line break, including U+0085 and U+2028) and JSON
`{"name":"password","value":"…"}` mask their value. Tag and plist text is
trimmed of space, tab, CR, LF, VT and FF only, identically in both runtimes. Only a
complete matching closing tag ends an element value; a longer tag name sharing
the same prefix cannot expose the remaining value. A secret key/name attribute
also overrides an outer element's ordinary alias prose exception.
Structured `{…}`, `[…]`, `(…)`, `$(…)` and `${…}` values consume their
contents, including ambiguous glued tails. Unclosed openers (`"`, `'`, `"""`,
`(`, backtick, `<`) fail closed through their indented continuation. YAML `|`/`>-` blocks, triple quotes and adjacent quoted values are masked
through the extended value rather than only the first token.

Quoted values use escape-run counting rather than a backtracking expression.
Ordinary JSON, enclosing JSON string layers and their Python-style `repr()` forms do
not have a fixed nesting cap: delimiter runs are counted directly, without
recursive JSON decoding. Complete quoted values may span lines; truncated values
are masked through their line, and ambiguous glued quote tails fail closed
through the line. A comma followed by a quoted key must include the closing
key delimiter and assignment separator to establish a record boundary; glued
text after closing brackets/braces remains part of the ambiguous value.
This is a credential syntax scanner, not an arbitrary data format parser.
Arbitrary encodings, unknown aliases and unmarked prose values remain outside
its contract.

Secret-named space-separated flags consume their next token even when it begins
with `-`, so `--password --verbose` masks `--verbose`. Outside recognized command
lines, common help words and lowercase prose words ending in sentence punctuation
remain readable. Credential-shaped tokens do not become prose merely because
they end in punctuation. Command lines beginning with `cmd`, `kassiber`,
`bitcoind`, `bitcoin-cli`, `electrs`, `lncli`, `lightning-cli`, `curl`, `python`,
`node`, `env`, `sudo` or `docker` establish value context, including a leading `$`
or `>` prompt. `--seed-words` followed by a standard mnemonic word count remains
help/count metadata. Both runtimes treat CR, LF, U+0085, U+2028 and U+2029 as
line starts and use ASCII identifier/scheme boundaries, including next to
non-ASCII prose.

The `://` and `//` delimiters establish URL context whatever precedes them, so a
lookalike, zero-width or punctuation character in the scheme (`httpѕ://`,
`http\u200b://`, `http_://`) cannot exempt userinfo, and quoted or glued
scheme-relative `"//user:password@host"` is covered. The scanning view
normalizes fullwidth ASCII, the long-s and small-commercial-at lookalikes.
Schemeless `token:token@host` userinfo is masked with or without a key
(`https_proxy=`, `DATABASE_URL=`, `dsn=`), including before a later scheme in
the same token; `mailto:`, `xmpp:` and `sip:` addresses remain readable. Every scheme occurrence gets a bounded candidate, including URLs
inside paths, query values, archives and comma/semicolon/pipe lists. Ambiguous
prefixes survive nested-scheme
detection so a credential cannot hide by containing `://` itself.

All RFC 3986 userinfo characters, percent escapes and repeated `@` are covered;
masking reaches the last ambiguous userinfo terminator. A nested delimiter glued
to an unfinished authority (`a%40b:#x%2F%2F@host`) continues that userinfo
rather than starting a new URL. A decoded space or line
break remains credential data: only whitespace present literally in the original
text can establish a token boundary. Malformed or ambiguous credentials can
extend across literal slashes, whitespace and line breaks and may remove host
context. This is deliberate: losing context is preferable to leaking a byte.

Readability exceptions apply only to clearly credential-free URLs: ordinary
paths, handles and package/version references (such as `medium.com/@bob/post`,
`@scope/name` and `pkg@1.2.3`), and a following email on another line, without a
user:password shape or opaque credential-looking token. A recognized ordinary
host/path before `@` cannot acquire userinfo from that later `@`. Opaque runs,
malformed authority prefixes, ambiguous ports and credential-shaped path text
remain conservatively masked. For example, `HTTP://~/opaqueCredential@host`
is not treated as an ordinary public path. A complete credential endpoint also
ends at original whitespace, preserving an unrelated following line; an encoded
`@` ends it only before a dotted, bracketed or port host or ordinary words, since
`%40q (TOKEN@host` may be one malformed userinfo. A line break after an encoded
`@` never ends it when the next line's first token reaches an `@`
(`https://admin:Pw9%40Le` wrapped before `ak@db.example.org`): the wrapped line
is still password. A literal `#` after a bare token that is not a dotted, port
or bracketed host starts no fragment when a later `@` follows
(`https://Pw9#Leak@host` is userinfo through the `@`), while
`https://example.com/#/user@host` stays readable. A dotted user with a numeric
password (`https://alice.smith:12/34@host`) is userinfo, not a host and port.
A complete public URL followed by literal whitespace and a later email, handle
or path (`https://example.com/documentation please email a@b.c`) stays readable,
however long its path words, unless those words or the text before the later
`@` contain capital runs or mixed letter/digit runs; named query values are left
to the keyed scanner. A public `@handle` path cannot license `handle:password`.

The offset-preserving view recognizes JSON escaped slash runs and Unicode
escapes, numeric HTML entities (and `&colon;`, `&sol;`, `&commat;`, `&quot;`,
`&apos;`, `&lt;`, `&gt;`, `&amp;`, `&equals;`, `&Tab;`, `&NewLine;`) and up to three
percent-encoding
layers, including fully encoded nested URLs and keyed parameters. Both raw and
decoded views undergo keyed detection. Output retains original spelling outside
masked spans. Deeper percent encoding and other arbitrary encodings remain
best-effort. Never emit raw secret-bearing argv, payloads or configuration on
the assumption that this backstop can recover their schema.

Telegram `/bot<id>:<token>` paths, Slack `hooks.slack.com/services/…/…/<token>`
paths, Discord `/api/webhooks/<id>/<token>` and versioned `/api/v10/webhooks/…`
paths and Slack `xox?-` tokens for any letter (`xoxb-`, `xoxe-`, `xoxc-`) and
`xapp-` app tokens are masked through the next literal whitespace. Slack
`workflows/` and `triggers/` paths, and a `services/` path without both IDs,
are masked from the path kind onward. Once a URL's path, query or fragment starts, a literal line
break ends it unless the next line's first token continues the userinfo with an
`@`; a non-public URL therefore cannot merge with a later email or credential
URL on another line.

Candidate segments and structured scopes advance once; suffixes are not repeatedly
rescanned. Each record's line table (indents, the next shallower line and YAML
block ends) is built once, so a continuation end is a lookup however many keys
and lines share it, including an indentation staircase; name/value, userinfo
and count checks scan forward without backtracking. Escape-run counting and the fixed percent-decoding
passes are linear in input length; each adversarial shape is checked on its own
to 400,000 characters. A record longer than 1,000,000 code points is replaced
whole by `[redacted-oversized]` before any scanner runs. Six seeded generators
each produced 100,000 compositions. Their cases are frozen as locked test data
(`tests/fixtures/secret_redaction/`, fetched by `scripts/fetch-test-data.sh`),
generated by the reviewers' original Python generators with their
independently authored distributions and RNG; the fourth to sixth also cover
further seeds, which run only with `cargo test -- --ignored` (no CI job runs
them yet). `crates/envelope/tests/reviewer_corpora.rs` runs them through
the backend floor (`redact_secret_text`), and `generated_corpus.rs` the first,
LCG-generated corpus (also run through the desktop's log store); see
[the Rust floor](#rust-mirror). The sixth checks every
planted name, flag, URL, provider and chat-service secret, including the
concatenated names, split flags and chat paths it was written to find. The fifth checks
planted secrets and numeric PIN/OTP codes inside the contract; zero-width noise
inside a key, prose-only provider errors, bare `twofa` and count-shaped numeric
names are outside it. All six assert
that no four-character planted secret fragment survives and that complete output
streams have the same SHA-256 digest in both runtimes; the first four also assert
that planted identifiers, hostnames, prose and help remain readable.

### Rust mirror

[`crates/envelope/src/redaction/scanner.rs`](../../crates/envelope/src/redaction/scanner.rs)
is the free-text scanner, and
[`floor.rs`](../../crates/envelope/src/redaction/floor.rs) holds the key,
descriptor and token patterns and `is_sensitive_key`. They were ported
function by function from the Python reference (`redaction_scanner.py` and
`redaction.py` at the `archive/python-backend` tag), whose regular
expressions are written out as matchers that accept exactly what Python's `re`
accepted, over code points, with no regex engine; a surrogate stands in as a
private-use character, as elsewhere in the envelope. Both files use only the
standard library, so the desktop app
([`secret_floor.rs`](../../crates/kassiber-desktop/src/secret_floor.rs)) compiles
the same source for its supervisor's stderr tail, lifecycle records and error
details (with the eight-level `[truncated]` depth of `redact_secret_value`)
and its log store. Its `floor_covers_the_backend_scanner_corpus` test checks
that the desktop floor never redacts less than the backend over the scanner
family corpus.
Every Rust caller (daemon errors and log ring, chain and wallet diagnostics,
metadata history, provider previews) goes through these functions.

`crates/envelope/tests/scanner_corpus.rs` checks the output byte for byte
against the frozen Python output for every case of the shared fixture corpora
(`crates/envelope/tests/data/secret_floor.txt`). The desktop's log store runs the operational, secret,
review-regression (5e–5i), generated, oversized, stress and scaling fixtures
through its own floor in `crates/kassiber-desktop/src/reports/diag/redact/corpus_tests.rs`
(the timing tests in release builds only). `scanner_scaling.rs` times every scaling
and stress shape at 40,000 and 400,000 characters in thread CPU time (release
build); `scanner_families.rs` names one test per rule family, which the entries
of the envelope crate's mutation catalog must make fail.
