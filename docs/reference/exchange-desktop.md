# Exchange API connections in the desktop

The desktop connects Kraken, Coinbase, Binance, Bitpanda, Bitvavo, Bitstamp,
Bitfinex, Bitcoin.de and Coinos through a read-only API key (Coinos: its
read-only token) and syncs their history on request. Each setup and sync runs
the [exchange API framework](rust-exchange-sync.md) the CLI's
`wallets sync-<kind>` commands use ([Bitpanda](bitpanda.md),
[Bitvavo](bitvavo.md), [Bitstamp](bitstamp.md), [Bitfinex](bitfinex.md),
[Bitcoin.de](bitcoinde.md) and [Coinos](coinos.md) have their own pages).
Coinos is not picked here: its one setup ([desktop setup](coinos.md#desktop-setup))
recognizes the token, a coinos v3 export and the Savings key, and creates the
account wallet through `ui.connections.exchange.create` and syncs it through
`ui.connections.exchange.sync`; a `coinos` wallet's page is the exchange card
below, and the token check below is the one `ui.connections.coinos.test` runs.

## Flow

1. **Pick the exchange.** The Add connection dialog lists Kraken, Coinbase,
   Bitpanda, Bitvavo, Bitstamp, Bitfinex, Bitcoin.de and Binance under
   Exchanges (setup kind `exchange-api`); Coinos is its own entry under
   Merchant. All but Kraken and Coinbase can also read the exchange's export,
   and their setup asks
   [key or file](desktop.md#add-connection-key-or-file) first.
2. **Create a read-only key.** The setup shows where to create the key and
   which of the exchange's permissions to turn on and leave off. The scopes
   follow what each sync reads:

   | Exchange | Turn on only | Kassiber checks |
   | --- | --- | --- |
   | Kraken | Query closed orders & trades, Query ledger entries, Query funds (the deposit and withdrawal status: a BTC movement's txid or Lightning rail) | nothing more: Kraken does not report a key's other permissions |
   | Coinbase | CDP Secret API Key, ECDSA (ES256), View only for the chosen portfolios | the full key name and private PEM are checked locally, then the accounts page is read. Coinbase App does not report other grants here |
   | Binance | Enable Reading | `GET /sapi/v1/account/apiRestrictions` at test and sync. Reading is required. Only `enableReading` and `enableFixReadOnly` may be on among `enable*` and `permits*` flags |
   | Bitpanda | `transaction`, `trading` | `GET /v1/api-keys/current` at test, preview and sync. Both reads are required. Write and unknown scopes are refused |
   | Bitvavo | View access | nothing more: Bitvavo does not report a key's permissions, so the guide asks to leave Trade digital assets and Withdraw digital assets off |
   | Bitstamp | Account balance, User transactions (leave orders, withdrawals, deposits and transfers off) | nothing more: no Bitstamp read reveals a key's other permissions, so the guide names each one to leave off |
   | Bitfinex | Account History and Wallets read permissions | `POST /v2/auth/r/permissions` must confirm both reads and no write flags |
   | Bitcoin.de | showPermissions, showAccountLedger, showMyTrades | `GET /v4/permissions`: a key granted any method but the documented reads is refused |
   | Coinos | the read-only token from the signed-in coinos.io/docs page (never the main token) | the token's payload, locally, before any request: the main token (id without `-ro`) is refused; then `GET /me` must be refused |

3. **Paste the key** (and secret; Bitpanda and Coinos have none). The fields are password
   inputs; the values stay in the form until it saves or closes.
4. **Test connection** (`ui.connections.exchange.test`), or **Create
   connection**, which runs the same test first and goes on when it passes.
   This is the first request to the exchange. A successful check confirms the sampled reads.
   Further pages or an individual transaction can still fail. The checks use
   Kraken's first `TradesHistory` and `Ledgers` pages,
   Coinbase's first accounts page, Binance's API restrictions, Bitpanda's
   scope list, currencies and a one-row operations page, Bitvavo's
   BTC balance and a one-row history page, Bitstamp's BTC balance and a
   one-row user transactions page, Bitfinex's permissions, one BTC ledger
   entry and its wallets, Bitcoin.de's permission check and one
   statement page, and Coinos's local token check, one payment and the
   refused `/me`. The test writes nothing. After a changed
   credential, saving tests again. White space inside a pasted key is dropped.
5. **Create connection** (`ui.connections.exchange.create`). Saving the
   key and creating or attaching the wallet use one local transaction.
   A failed wallet step leaves no backend or changed bootstrap settings.
   The backend has the same fields as a CLI-created backend (named after
   the exchange, then `<kind>-2`, ...). A new wallet has the same label,
   kind and `{"backend": name}` as one created by the CLI's first
   `wallets sync-<kind>` run. A wallet that already
   has the label is refused (`conflict`), because the CLI sync would import
   into it. When that wallet is a compatible CSV wallet of the same exchange without a key,
   the refusal names it (`attachable_wallet_id`, `attachable_wallet`) and the
   dialog offers to add the key to it instead (`wallet` argument): the wallet
   gains `backend` in its config and becomes a hybrid source whose API keeps
   recent activity current while its CSV runs cover older history
   ([sources](desktop.md#sources-live-sync-and-file-snapshots)). Binance's
   supplemental CSV accepts a key. Its complete Transaction History export
   cannot share an account with the API. The dialog offers no attachment
   for that export, even if its wallet is still empty. Rows
   deduplicate by external ID and fingerprint, so CSV and API rows only match
   where both carry the same transaction ID scheme; for exchanges with shared
   provider IDs (all except Binance, and excluding content-derived IDs such as
   Bitcoin.de statement rows), rows another wallet of the same account already
   holds are filled in there
   ([imports](imports.md#import-runs-and-rolling-one-back)). The key lives in the book's `backends` row, inside SQLCipher when
   the book is encrypted, and no kind returns it.
   For a new Kraken, Coinbase, Bitpanda, Bitvavo or Bitstamp connection
   with immediate import, submit first reads the history once under the
   click's consent (`ui.connections.exchange.preview`). This read writes
   nothing and skips balance and funding lookups. If only the crypto
   mapping refuses a row, Kassiber tries Bitcoin locally with the pages
   already read. Network, permission and protocol errors stop the preview.
   The dialog asks nothing: when the history holds other crypto assets the
   connection keeps them (`asset_scope: crypto`), and says why when Kassiber
   cannot read them. Without immediate import a new connection starts with
   Bitcoin, and its first sync offers the other coins it found.
   Binance, Bitfinex, Bitcoin.de and Coinos skip this check.
   A wallet that is being attached keeps its own scope.

   A preview token asks create to run a fresh first sync after saving.
   For a crypto wallet the token checks the previewed Bitcoin rows and
   other assets. A stale preview removes the new connection and checks
   once more only if the saved records are still safe to undo. If the book
   changed while the provider was being read, Kassiber keeps the saved
   connection and reports a sync error. A Bitcoin-only answer accepts
   newer history. No database write lock spans the network reads.
6. **Sync now** (`ui.connections.exchange.sync`), either right after creation
   when the user ticks **Import history right after adding the connection**
   (off by default) or from the wallet page. It runs `wallets sync-<kind>
   --backend <the wallet's backend> --wallet <wallet>`. A long history
   or a [provider limit](rust-exchange-sync.md#retrying-a-page) can take
   several minutes. If the connection was saved and the first sync fails,
   the dialog closes and opens that wallet with the error. Use **Sync now**
   there to retry with the saved key. Closing a running dialog never
   redirects a later setup form to the earlier wallet.

During a long read the setup form or the wallet's sync card shows the
current API request number. If the provider requires a pause, it also
shows how many seconds remain until the next attempt. This uses the
running read's [local progress](daemon.md#exchange-and-coinos-reads) and makes no
additional provider requests.

The dialog remains usable during provider waits. Leaving a check or asset
preview, changing the inputs it uses or closing the form drops its reply
and asks the daemon to stop the read. This also applies when switching
between the API and a file. Going back clears the credentials. Selecting
the same source again opens a fresh form. Once a save has been submitted,
the source stays fixed until it finishes. A profile change in another
process interrupts setup reads as well.

The result of a manual sync belongs to that wallet even after navigation.
Two wallets can finish in either order. The card and wallet menu explain
the same provider errors.

## Wallet page

A wallet is an exchange API connection only when it is of an exchange kind
and its configuration names a backend: the configured source decides, for
every exchange, not the kind alone. A backend beside a file source still
makes it an API connection. A wallet of an exchange kind that
imports a file (the Bitvavo or Bitfinex CSV, the Binance supplemental CSV, a Kraken
wallet with a source file) keeps its file refresh, is not listed by
`status` and is refused by `sync` ("has no exchange API key attached")
until `create` attaches a backend to it with `wallet`. Attaching keeps its
file source.

An exchange wallet's page shows an exchange card instead of the chain refresh:
whether its key is stored, its last sync (time, new and read rows, skipped
entries and outstanding or cancelled Coinbase activity) or its error, and
**Sync now**. When the current sync reports a provider BTC balance, the
card also compares it with the book's balance while the book remains open.
The balance is masked when amounts are hidden, and a mismatch adds a note
naming the usual causes. The sync's toast names the
new rows, the rows already in the book and the updated rows ("3 new · 120
already in the book · 2 updated"), and the card and toast add one line when
the exchange states values the book kept (`corrections_ignored`). A sync the
daemon refused for rows that look like rows the book has
(`import_changed_rows`, [re-importing a newer export](imports.md#re-importing-a-newer-export))
pauses the sync. A short toast points to the card. The card gives the
counts and, outside privacy mode, up to three examples comparing the
date, asset and amounts or fees. **Keep the book's rows** and **Import
them as new transactions** apply to all the unresolved differences.
Both run Sync now again with `changed_rows` and the
[reviewed differences](daemon.md#review-operations) in `changed_rows_digest`.
A changed amount requires a new answer. After reopening the book, run
**Sync now** to check the current differences. An API sync has no file
import run to undo. This also applies to the first sync after saving a key.
The setup form closes and
the saved wallet opens for the decision, including when a key was added
to a CSV wallet. A kept difference is remembered, so the next Sync now
does not ask about it again. The header
Refresh runs the same sync. Full rescan is hidden. The dialog uses the
error code and known reasons for localised guidance. A generic error can
also include the daemon's scrubbed message and hint.

| Code | Shown as |
| --- | --- |
| `auth_error` | check key, scopes, IP restrictions or activation. Rejected timestamps or nonces point to the system clock and a dedicated key |
| `rate_limited` | the provider's suggested wait when it is between one second and a day, a temporary IP block for Binance HTTP 418 or a general retry hint |
| `upstream_error` | the service is temporarily unavailable |
| `credential_echo` | the response contained credentials. Nothing was imported. Replace the key |
| `network_egress_disabled` | offline mode stopped the request |
| `exchange_source_changed` | review the changed connection and start a fresh sync |
| `project_operation_in_progress` | the wallet is already syncing or all eight provider slots are in use |
| `protocol_error` | an answer Kassiber cannot read safely; nothing imported |
| `validation` | an entry Kassiber cannot book safely, such as Bitpanda's unrecognised types, Bitvavo's stablecoin trades or Bitfinex's margin and unknown ledger entries; nothing imported, please report it |
| `config_error` | incomplete credentials, an invalid Kraken secret or a Coinbase key in the wrong format |
| `plain_http_refused` | the URL is plain `http://` to another machine, or through a proxy on another machine; nothing was sent ([privacy and security](privacy-and-security.md)) |
| `backend_timeout`, `network_error`, `app_error` | unreachable, slow, or an HTTP error |

### Other crypto assets

A wallet's `asset_scope` ([plan 24](../plan/24-crypto-assets.md)) decides
whether a sync keeps crypto assets other than Bitcoin. When the last sync
reports `assets.skipped` and the wallet's scope is `bitcoin`, the card names
them ("Also found ETH, SOL, BEST: 42 entries") with **Also track these
assets**. That stores `asset_scope: crypto` through `ui.wallets.update`, then
runs Sync now; rows already imported deduplicate by external id. A `crypto`
wallet says so and offers **Track Bitcoin only**. Switching back only stops
later syncs and imports from keeping other assets: the rows already imported
stay in the book, and the confirmation says so (exclude them on the
Transactions page to keep them out of reports). Both directions use a confirmation bound to
the wallet ID and the open book. No extra passphrase is needed. Nothing is sent
until Sync now runs. `assets.excluded` (stocks, ETFs, metals) is named as not
imported, without a toggle; so is `assets.unread`, the other coins of an
exchange Kassiber reads only Bitcoin from (Bitfinex, Bitcoin.de), named as
not imported with the generic CSV/JSON import as the way to record them.
`swap_pairs` above zero is named as the paired crypto-to-crypto swaps.

The provider import result in the Add connection dialog shows the same
prompt. Turning other assets on there imports the same file again with the
arguments of the import the user just ran; when the dialog kept no path
(a bundle import), it asks the user to choose the file again. Kassiber never
re-reads a file the user did not choose for that import.

A sync stores its outcome on the wallet it ran for, including when the CLI
resolved the wallet without `--wallet`. The rows and the successful outcome
commit together. A cancelled read or a changed source leaves the previous
outcome intact. The `config_json.exchange_sync` record contains `status`, `at`, the
counts, and for a failure only its error class: `auth`, `rate_limited`,
`offline`, `network`, `protocol`, `validation`, `config`, `plain_http`, or `other`. Provider
text (messages, hints, response bodies) is never stored: the status read
reports a stored failure as the class's error code and Kassiber's own
explanation. Older records that held text are rewritten to their class when
the book opens, with `secure_delete` on, and the WAL is checkpointed and
truncated; until that truncate completes (a reader can hold old pages) the
cleanup stays pending and later opens retry it
([compatibility](database-compatibility.md)). A
success also stores `last_synced_at`. `ui.connections.exchange.status` reads it, so it survives a
restart, and source coverage and completeness use it. API syncs record no
import run ([imports](imports.md#import-runs-and-rolling-one-back)).
What the card shows besides the stored record (`provider_balance`, `assets`,
`swap_pairs`, `corrections_ignored`, `changed_rows`) is never stored: it stays
in the open book's memory for the sync that produced it, and `status` adds it
only while that sync is still the wallet's stored last one.

## Daemon kinds

The desktop allowlist includes these Rust-only kinds. Status is a local read.
The others require the operator capability. All reject unknown arguments.
The desktop requests progress with the top-level `report_progress` flag
on test, preview, create and sync. The table describes terminal replies.

| Kind | Arguments | Network | Answer |
| --- | --- | --- | --- |
| `ui.connections.exchange.status` | `wallet?` | none | `connections`: per exchange wallet of the active profile, `wallet_id`, `wallet`, `exchange`, `provider`, `backend`, `backend_configured`, `syncing` (only while this daemon is fetching the wallet history), `has_api_key`, `has_api_secret` (null for Bitpanda and Coinos), `asset_scope` (only once the wallet stores one; absent means `bitcoin`) and `last_sync` (the stored `status`, `at`, `imported`, `updated`, `fetched`, `skipped`, or a failure's class as its error code and Kassiber's explanation; for a sync this open book ran also `provider_balance`, `assets`, `swap_pairs`, `corrections_ignored` and `changed_rows`) |
| `ui.connections.exchange.test` | `backend`, or `exchange`, `api_key`, `api_secret` (except Bitpanda and Coinos), `url?` | the explicit check above with bounded retries | `exchange`, `ok`, `read_only` (true when the exchange confirmed it, null when it does not say) |
| `ui.connections.exchange.preview` | `exchange`, `api_key`, `api_secret` (not for Bitpanda or Coinos), `url?` | the sync's history reads, once (none for Binance, Bitfinex, Bitcoin.de and Coinos) | `exchange`, `other_assets` (rows per crypto ticker other than Bitcoin), `excluded`, `unread`, `bitcoin_only` (false, with `bitcoin_only_error`, when the history trades BTC against another coin), `crypto_error` (when only the crypto scope's mapping refuses an event: the preview then maps the same pages in Bitcoin scope and offers no choice), `choice`, `preview_token` (binds the book, the exchange and the history's Bitcoin rows and other assets) |
| `ui.connections.exchange.create` | `exchange`, `api_key`, `api_secret` (except Bitpanda and Coinos), `label?` or `wallet?` (attach the backend to that existing wallet of the same exchange, such as a CSV-imported one, instead of creating a wallet), `asset_scope?` (a new wallet's scope; refused with `wallet`), `preview_token?` (then the create also runs the first sync; a wallet that keeps other assets syncs exactly the previewed history, its Bitcoin rows and other assets, and a changed history refuses with `import_preview_stale` if safe to undo, otherwise returns `sync_error`; a Bitcoin-only answer binds no history, because the preview is the crypto scope's read; an exchange that reads only Bitcoin hands out no token), `url?` | none, or with `preview_token` the sync's reads | `exchange`, `wallet` (`id`, `label`, `kind`), `backend` (the redacted backend row), and with `preview_token` `sync` (the sync's data) or `sync_error` (its error; the connection stays) |
| `ui.connections.exchange.sync` | `wallet`, `unattended?` (Kassiber started it), `changed_rows_digest?`, `changed_rows?` (`skip` or `import`, the answer to an `import_changed_rows` refusal; see [re-importing a newer export](imports.md#re-importing-a-newer-export)) | the CLI sync's reads | the CLI's `wallets.sync-<kind>` data |
| `ui.connections.exchange.cancel` | `target_request_id` of one outstanding test, preview, Coinos discovery or `unattended` sync | none | `cancelled` reports whether a unique read matched. The original request gets its own terminal reply. Saves and the user's own syncs cannot be dismissed this way |

`url` defaults to the exchange's public API and exists for tests and
proxies; the desktop never sends it.

## Consent and privacy

- Launch, route mounts, the wallet page, `status`, saving without a preview
  token and background freshness send nothing. A saved exchange backend alone
  grants no permission to connect.
- While **Keep wallets up to date** is on, the desktop reads an exchange again by
  itself, also after an app start: only one that synced before with its saved
  key, once a day, or after a failure that passes (rate limit, offline,
  network). After a changed key, address or account the next sync is the user's again.
  Turning the switch off ends a running read. `status` marks these with `due`. The request says `unattended`; the
  daemon refuses it for an exchange that is not due and keeps no record of a
  failure that passes. A refused key or an open question is recorded and shown
  as for any sync, and is not tried again by itself.
- `test`, `preview` and `sync` each mint one explicit-trigger consent for
  their exact route: `test` and `preview` bind their kind, book, exchange and
  transport; `sync` binds what the CLI command binds (book, profile, wallet,
  exchange, transport). `test` and `preview` revoke their grant when they
  return. Every request rechecks the gate,
  so offline mode or `KASSIBER_NO_EGRESS` stops either before its first
  request, and the sync's publication savepoint is rechecked too.
- An echoed key or secret is withheld from every error, as for the CLI, so
  neither reaches the reply, the RAM logs, the stored last-sync record (which
  keeps only an error class) or
  the book. Request arguments named `api_key` and `api_secret` are sensitive
  to the shared redaction.
- `ui.wallets.sync`, `ui.freshness.run` and background freshness still treat
  exchange wallets as sourceless, and no assistant or MCP tool calls these
  kinds. After setup the user's **Sync now** button or a full-book refresh
  from the title bar (Cmd/Ctrl+R) starts a sync. The title-bar refresh runs
  `ui.connections.exchange.sync`
  once per exchange wallet with a key after the book refresh. Each of those
  requests carries the originating book's `expected_scope`. The daemon
  rechecks the verified context under the write lock before saving a
  connection or publishing an import. The sequence
  stops when the book or daemon session changes. A second refresh during
  this sequence reuses it. A sync from the wallet menu, the wallet card
  or setup that overlaps the status read or covers a queued wallet counts
  toward the same refresh. A failed connection or a paused import leaves
  later wallets in the queue.
  Each of those syncs shows like Sync
  now in the notification list (a running connection sync, then a result, or a
  failed-sync condition on that connection) and on an open wallet's exchange
  card, whose status is re-read. Menu-driven book refreshes do not.

## Verification

- `crates/wallets/src/file_import/exchange_api/tests/desktop_api.rs`: each
  exchange's check over the signed loopback fakes (requests, read-only
  verdicts, Binance's refused flags including unknown ones, Bitpanda's
  trading-key refusal), consent, offline and missing-key refusals before any
  request, echoed credentials withheld, and a new connection's wallet plus
  sync leaving exactly the CLI sync's rows.
- `crates/kassiber/tests/desktop_asset_scope.rs`: `ui.wallets.update`
  legacy requests storing `asset_scope` behind the plaintext acknowledgement or the
  passphrase, refusing other values, leaving imported rows unchanged when it
  switches back, and the status naming the scope only once it is stored.
- `crates/kassiber/tests/desktop_sources.rs` exercises a blocked HTTP
  response, concurrent status, two overlapping CSV exports imported during
  the same wallet's sync, cancellation, offline mode, replacement of a
  saved key, atomic publication, stale setup cleanup and recovery through
  the saved wallet in both the CLI and the daemon.
- The desktop app's unit tests (`crates/kassiber-desktop`):
  `wallets::add::exchange::model` (the eight exchanges, their key guides
  with exact scopes, exactly the trimmed credentials, that only a wallet with
  a backend is an API connection, exact msat as BTC),
  `wallets::add::exchange` (the provider balance line, and answer routing: a
  sync answer stays with its wallet, an earlier test's answer is not the
  current form's result), and
  `wallets::assets::model` (the assets block, ticker order, when the asset
  scope prompt shows, the source ID in `ui.wallets.update`, and that
  only a path chosen for this import replays it). The scenes
  `wallets-detail-exchange-card-assets`, `…-assets-confirm-de` and
  `…-card-crypto` render the card's balance and asset scope states. The
  `…-card-review` and `…-card-review-masked` scenes check that a changed
  amount is visible for review and stays out of the masked card and
  accessibility tree.
- `crates/wallets/scripts/exchange_mutations.json`: the desktop entries, each
  killed by named tests.
