# Demo books

Kassiber offers two offline examples. Both are disposable Austrian books
with sample prices, separate from the user's books.

- **Private demo** starts with an empty database and two sample statements.
  The long-term savings and everyday wallets contain 84 transactions from
  January 2024 through November 2026. Monthly purchases, spending and two
  sales run through the regular journal engine. There are no stores.
- **Business demo** opens the original roastery book with four BTCPay stores
  on two sample domains. Open **Wallets & sources → Stores**.
  Café Wien and Online shop share the Merchant 2022 wallet, Tasting tickets
  uses the earlier Merchant wallet, and Wholesale uses Liquid Payments.
  Online shop maps Lightning to a separate LND wallet. Café Wien uses a
  Bark (Ark) wallet for BTC-ARK and keeps Lightning invoices as records only.
  **… → Payment methods** shows the sample record counts. The 72
  invoice and payment pairs refer to existing receipts and add no new balance.

## The roastery

The book `Regtest Demo` represents a small, invented Austrian
roastery holding about 13 BTC. Its active profile has 18 wallet connections
and covers 2017 to 2026. Exchange purchases fund the
treasury, customers pay the merchant wallet, the hot wallets are swept to
treasury and cold storage, wallets are rotated to newer script types, and rent,
payroll, hosting, tax advice, contractors and hardware are paid in bitcoin,
each with its sample invoice or payslip attached. It also holds reviewed
custody, source-of-funds cases, filed reports and evidence, priced with
synthetic regtest rates. It is an Austrian book (moving average): coins
bought before 1 March 2021 are Altbestand, so its reports show tax-free
disposals beside taxable Neubestand gains. Every on-chain Bitcoin transaction's
graph is complete offline. Liquid's confidential amounts stay hidden.

The first loan has two collateral returns. A synthetic Bitstamp statement
entry on 10 May 2023 settles the last 10,000 sats after 1,190,000 sats were
returned on chain. The miner fee stays separate. The second pledge remains
open without a return.

The sample adds eight November 2026 transactions after the original history.
Bitstamp and Bitvavo each have two purchases in a sample statement. The LND
and Bark wallets each have two sales receipts, separate from the 72 invoices.
The watch-only 2-of-3 multisig reserve starts empty. The journal engine
processes the new activity when creating the copy. Existing filed reports
stay as they were.

The sample includes explicit sources for the new receipts and purchases and
for recurring customer payments, exchange withdrawals and pool payouts in
the scenario. The 3 November 2026 payroll payment (LA-2026-0011) illustrates
a source-of-funds export. The demo allocates 1,028,460 sats from a 2021
exchange withdrawal through the 2024 cold-wallet migration and the October
2026 treasury transfer. This allocation is a synthetic review decision.
Other payments may still need evidence. The saved missing-origin example
remains blocked. These additions apply when creating a fresh business demo.

## Starting it

- On Welcome or the lock screen, open **Try the demo** and choose an
  example. The book switcher also offers both examples. When a demo is open,
  the switcher offers the other example, **Leave demo** and **Reset demo**.
  The **Demo** tag beside the page title opens the same switcher.
  In the demo the Overview
  shows no sync line or **Add connection** (nothing connects to it), prices are
  labelled **Sample prices**, and **Stack goal** uses the demo's own target (a
  round one above its stack) instead of the user's, which is never changed
  there. Source coverage is read as of the sample's own end: a source that
  is only *behind* today counts as current, so Reports, Wallets & sources
  and the notifications raise no "sources behind" warnings for a copy that
  no backend could bring forward. A failed sync or a source never imported
  still shows (`wallets::coverage::freeze` in the desktop).
- Run `kassiber projects demo [--example private|business] [--path DIR]`
  from the CLI. The default is `business`. The command prints the selected
  `example` and the copy's `data_root`. Use the latter with `--data-root` like
  any explicit book.

Each start and reset creates a fresh copy of the selected example.
Only its [AI providers](#ai-providers) carry forward. Switching examples
keeps the previous example on disk. **Leave demo** reopens the original
book even after switching between examples.

## Where it lives

`kassiber projects demo` writes a new directory
`<base>/<UTC stamp>-<hex>/` with the usual layout (`config/settings.json`,
`data/kassiber.sqlite3`, `attachments/`, `exports/`) and the marker
`config/demo.json`. `<base>` is `--path`, or `demo/` under the state root.
The desktop passes `KASSIBER_DEMO_ROOT` as `--path` when it is set, so tests
and development runs stay out of the real state root.

The first creation in a demo directory leaves an empty
`.kassiber-demo-v2.lock` file there. Keep it alongside the copies. Older
single-example CLIs refuse a directory containing this file before they
can copy providers or remove either example. Use a separate empty
`--path` to try an older CLI. Current versions hold an exclusive lock
on the file while creating, cleaning up and indexing a copy. For a desktop
launch the CLI keeps that lock until the app adopts the new daemon or
abandons the switch. A second creation in the same directory returns
`demo_in_use`. Retry after the first launch finishes.

The command normally carries providers from the newest earlier copy of
that example and removes earlier generations and unfinished copies under
`<base>`. During a desktop reset, the desktop passes the active generation
to the child process in `KASSIBER_DEMO_KEEP_ROOT`. Only a recognized copy
of the same example under that base can be retained. That copy supplies
the providers and stays open until the new daemon is ready. The CLI marks
the replacement with `.kassiber-demo-reset-pending`. The desktop clears
that marker once it adopts the new daemon. If the switch fails or is
abandoned, reopening the demo prefers the surviving copy over the unused
snapshot, including provider changes made after the failure.
If you switch books during creation, the desktop discards the old result
and releases the lock. A reset cannot start while a desktop provider
change or check is pending. While the CLI copies the demo, the desktop
refuses new provider changes for that session. Retry after the reset.

The command only removes directories
with a marker and never follows a symlink. Older markers without an
`example` identify the business book. A copy that
is still open on Windows stays until the next start. A `--path` that holds
anything else is refused (`demo_path_not_empty`), so the command never deletes
the user's files.

The demo is not registered in `config/projects.json`. It never appears among
the user's books and cannot be selected into one. `--data-root` and
`--project` are refused on `projects demo`.

The command then opens the copy like any book, which runs the schema
migrations, so a payload written by an older build opens on a newer schema.
From the CLI, it also builds the local analysis index (about 1.3 seconds), so
the first investigation does not pay for it; building the index grows the
business database from 25 MB to about 108 MB. When launched from the desktop
app (`KASSIBER_DEMO_HANDOFF=1`), the analysis index is deferred until the
first Chain Analysis or Privacy Mirror read so opening the demo does not wait
on the index write. Each copy has a fresh `database_instance_id`.

## Privacy

Creating and opening either demo contacts nothing. Both use manual backend
setup with the built-in public defaults disabled. Private uses local statement
rows. Its wallets have no source path. The bundled business book has no sync
backend. The payload build removed every backend row and the default backend,
set backend setup to manual, and tombstoned the built-in public defaults, so
none of them is added on open. It also removed the generator's wallet
`backend` and `source_file` keys. The local sample builder uses reserved
`.example` names to identify the LND node and the BTCPay stores. These
names have no server configuration, credentials or live connection.

- live wallet sync in the business example cannot reach a server;
- the desktop's title-bar **Connections** dropdown lists three
  sample rows (an Electrum/Fulcrum server and Explorer API/Esplora for Bitcoin
  and Liquid, on made-up regtest hosts), each tagged **Sample**, with no
  **Check connections** button. They exist only in the desktop view, are never
  written to the book or sent to the daemon, and are never probed;
- transaction graphs need no lookup: the bundled graph cache values every
  outside input, and the explicit **Look up on-chain** has no backend;
- AI and external agents work as in any book, behind the same
  acknowledgement, consent and plan gates. Nothing is sent until the user
  configures a provider and asks.

`crates/kassiber/tests/demo_book.rs` proves this with product egress allowed
and the strict test observer refusing every connection, loopback included.

In the desktop business demo, refreshing or rescanning the whole book
reloads the local views. It skips source sync, exchange follow-ups and the
associated journal rebuild. The bundled sources have no live servers.
An edit saved during a reload still triggers its own journal check.

An explicit individual wallet sync can still fail. A failed sync is recorded
like in any book: that wallet's source turns
blocking, and exports report it until a sync succeeds. In the demo,
**Reset demo** starts over instead.

Source-of-funds snapshots in the sample keep explorer links to the
generator's loopback explorer (`127.0.0.1`). The snapshots are hashed
evidence and stay unchanged. Kassiber opens such a link only when it is
clicked, in the system browser.

### Preferences

The demo daemon runs with its own `offline-mode.json`, `agent-access.json`
and `wallet-backend-lookup.json` under the copy's `config/`, through
`KASSIBER_OFFLINE_PREFERENCE_FILE`, `KASSIBER_AGENT_ACCESS_FILE` and
`KASSIBER_WALLET_BACKEND_LOOKUP_FILE`. `projects demo` seeds all three from
the user's current files. An absent file keeps its default (offline mode
off, agent access off, wallet-backend lookup on). If a present preference
is a symlink, exceeds 64 KiB or cannot be read safely, creation stops with
`demo_preference_unreadable` and leaves the prior copy in place.
`preferences_seeded` says which files were copied. The desktop passes the
returned `preference_environment` to the demo daemon and uses it for its
own writes of these files. The user's offline choice carries into the demo,
while turning offline mode off, enabling external
agents, or turning on Privacy's "Fill in transaction details from the
wallet's backend" inside the demo never changes the user's own settings. Window
and UI preferences (theme, language) stay shared. The desktop never stores
the demo as the open book or remembers a demo route. Preferences keep the
previous launch target and page without saving the workspace name, profile
name or tax settings. Returning to an encrypted book still requires unlocking it.

### AI providers

Providers, their keys and chats are stored in each book's database. The
first demo starts with only the seeded local defaults; a model is added in the
demo's **Settings → Assistant**, exactly as in a real book. Providers are not
copied from the user's books, so no key reference or remote acknowledgement
crosses from a real book into the demo.

For each example, `projects demo` copies the active or newest earlier generation's
`ai_providers`, `ai_provider_secret_refs` and `ai_provider_checks` rows along
with its `default_ai_provider` and seeded-provider settings. It copies them
column by column before removing the earlier generation, so a copy migrated
by another build can still supply providers. The command reports
`ai_providers_carried`. If it cannot read the earlier copy, it sets
`ai_providers_carry_failed` and the desktop warns that the providers need
to be set up again. Keys saved by a build before this
behaviour are in that copy's own keychain namespace and must be entered again
once. Chats and
everything else start fresh. **Reset demo** therefore keeps the demo's
providers, and **Leave demo** keeps the newest copy on disk for the next
**Try the demo** to carry them from. Keys the desktop keeps in the OS
keychain stay there. Each example has its own namespace under the demo
base (`kassiber_paths::demo_copy`). Business keeps the original namespace,
so a carried provider still finds its key. Private has a separate service
ID even for a provider with the same name. A key stored
in the provider row itself (set from the CLI, or where no OS credential store
is available) was already in the earlier copy's plaintext database and is
carried with its row. The earlier database is read only as a regular file
inside its copy, never through a symlink; a copy whose database is missing or
points elsewhere is a failed carry.

While a demo is open, desktop preferences keep the previous launch target
and page. Returning to an encrypted book still requires unlocking it. The
demo does not need a copy of the previous workspace name, profile name or
tax settings to restore that book.

The assistant starts each demo without a chosen model; the demo's carried
default provider and its default model take over, else its setup shows. A
model chosen in the demo is never remembered, and leaving the demo brings back
the real book's choice with the row it was made on, which the real book's rows
then judge as at a launch.

## External agents (MCP)

In the desktop app, turn on **External agents** in the demo's Settings →
Assistant and click **Allow on this book**. Your permanent
`kassiber mcp serve --desktop` host configuration stays unchanged: the desktop
passes the demo copy's own preference files (`KASSIBER_AGENT_ACCESS_FILE`,
`KASSIBER_OFFLINE_PREFERENCE_FILE`, `KASSIBER_WALLET_BACKEND_LOOKUP_FILE`) into
the demo's broker agent session, so agents use only the demo's grant and access
ends automatically when you leave, reset, or close Kassiber.

For CLI-only demo copies created with `kassiber projects demo`, the command
prints `mcp_server` with explicit pinned `--data-root` and `env` overrides:

```json
{
  "mcpServers": {
    "kassiber": {
      "command": "kassiber",
      "args": ["--data-root", "<copy>/data", "mcp", "serve"],
      "env": {
        "KASSIBER_AGENT_ACCESS_FILE": "<copy>/config/agent-access.json",
        "KASSIBER_OFFLINE_PREFERENCE_FILE": "<copy>/config/offline-mode.json",
        "KASSIBER_WALLET_BACKEND_LOOKUP_FILE": "<copy>/config/wallet-backend-lookup.json"
      }
    }
  }
}
```

Without those `env` entries a pinned CLI server reads the user's own agent
setting, and a manual CLI reset writes a new copy at a new path.

## The payload

The business book is compiled into the `kassiber` binary
(`crates/kassiber/assets/demo-book.sql.gz`, about 3.7 MB): a gzip'd SQL dump
that `flate2`, already a dependency, unpacks. Because CLI, daemon and MCP
server are one binary, every package carries it without a separate resource
file. The analysis index and AI tables are stripped; journals, rates, filed
reports and transaction graph references (`transaction_graph_cache`) are
kept. Attachment files travel in a staging table (`demo_payload_files`) that
`projects demo` extracts and drops. The local sample builder in
`crates/kassiber/src/real_store/demo/samples.rs` adds five wallets, eight
transactions and the store links when creating a copy. It
uses the BTCPay provenance writer for sample invoices and payments.
The same module builds Private independently using a fresh schema.

| | size |
| --- | --- |
| payload in the binary | 3.73 MB |
| restored database | 25 MB |
| after the index build | 108 MB |

### Regenerating the payload

1. Build the demo book with the regtest harness, without the BTCPay,
   Lightning and mempool-UI overlays (see [testing](testing.md)):
   `KASSIBER_REGTEST_DEMO_BTCPAY=0 KASSIBER_REGTEST_DEMO_LIGHTNING=0
   KASSIBER_REGTEST_DEMO_MEMPOOL_UI=0 scripts/integration-harness.sh demo-up`.
   The amounts come from `dev/regtest/scenarios/full_accounting.json`;
   `demo-up` also attaches the expenses' sample invoices
   (`dev/regtest/expense_documents_seed.py`).
2. While its backends are still reachable, fill the graph cache:
   `dev/regtest/fill_graph_cache.py --data-root <book>/data` (run it as its
   docstring shows) drives the daemon's user-requested wallet syncs, whose
   follow-up stores at most 50 transactions and 250 prevouts per pass in
   `transaction_graph_cache`, until no wallet has anything left to fetch.
   Graphs then show every outside input's amount offline.
3. `scripts/build-demo-payload.sh <book dir>` strips and compresses the book
   (embedding only the attachment files the book references, and naming
   backends in "Synced from …" by what they were),
   relabels the regtest stack's invented live quote (which the harness
   stores as a `mempool` price) as `regtest-demo-synthetic`, like the rest
   of the synthetic rate continuation, refuses one that still holds backend
   credentials, generator paths or a `mempool`-labelled rate, and writes the
   payload. It uses `sqlite3`, `gzip` and `python3 -I` (standard
   library only, for the Python-format wallet JSON); none of them is a
   product dependency.

The payload is source data, not a test seed; `scripts/check-no-test-tape.sh`
is unaffected.
