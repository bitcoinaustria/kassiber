# Demo book

Kassiber ships a sample book so anyone can click through the whole suite
without connecting a wallet: the book `Regtest Demo` of a small, invented Austrian
roastery holding about 13 BTC across thirteen
wallets on Bitcoin and Liquid from 2017 to 2026. Exchange purchases fund the
treasury, customers pay the merchant wallet, the hot wallets are swept to
treasury and cold storage, wallets are rotated to newer script types, and rent,
payroll, hosting, tax advice, contractors and hardware are paid in bitcoin,
each with its sample invoice or payslip attached. It also holds reviewed
custody, source-of-funds cases, filed reports and evidence, priced with
synthetic regtest rates. It is an Austrian book (moving average): coins
bought before 1 March 2021 are Altbestand, so its reports show tax-free
disposals beside taxable Neubestand gains. Every Bitcoin transaction's
graph is complete offline; only Liquid's confidential amounts stay hidden. It is a
disposable copy, kept apart from the user's own books.

## Starting it

- Desktop: **Try the demo** on Welcome or the lock screen, or **Try the demo
  book** in the book switcher. A notice says so once; then a **Demo** tag sits
  beside the book name in the title bar, and the book switcher (a click on the
  book name) holds **Leave demo** and **Reset demo**. In the demo the Overview
  shows no sync line or **Add connection** (nothing connects to it), prices are
  labelled **Sample prices**, and **Stack goal** uses the demo's own target (a
  round one above its stack) instead of the user's, which is never changed
  there. Source coverage is read as of the sample's own end: a source that
  is only *behind* today counts as current, so Reports, Wallets & sources
  and the notifications raise no "sources behind" warnings for a copy that
  no backend could bring forward. A failed sync or a source never imported
  still shows (`wallets::coverage::freeze` in the desktop).
- CLI: `kassiber projects demo [--path DIR]`, which prints the new copy's
  `data_root`. Use it with `--data-root` like any explicit book.

Each start, and each **Reset demo**, writes a fresh copy that keeps only the
demo's AI providers (see [AI providers](#ai-providers)). **Leave demo**
reopens the book that was open before and keeps the copy until the next
start, which removes it.

## Where it lives

`kassiber projects demo` writes a new directory
`<base>/<UTC stamp>-<hex>/` with the usual layout (`config/settings.json`,
`data/kassiber.sqlite3`, `attachments/`, `exports/`) and the marker
`config/demo.json`. `<base>` is `--path`, or `demo/` under the state root.
The desktop passes `KASSIBER_DEMO_ROOT` as `--path` when it is set, so tests
and development runs stay out of the real state root.

After writing the copy (and carrying the newest earlier copy's AI providers
into it), the command removes earlier copies under `<base>`:
only directories that carry the marker, never through a symlink. A copy that
is still open on Windows stays until the next start. A `--path` that holds
anything else is refused (`demo_path_not_empty`), so the command never deletes
the user's files.

The demo is not registered in `config/projects.json`. It never appears among
the user's books and cannot be selected into one. `--data-root` and
`--project` are refused on `projects demo`.

The command then opens the copy like any book, which runs the schema
migrations, so a payload written by an older build opens on a newer schema. It
also builds the local analysis index (about 3 seconds), so the first
investigation does not pay for it. The copy has a fresh
`database_instance_id`. It grows from 25 MB to about 108 MB once the index is
built.

## Privacy

Creating and opening the demo contacts nothing. The bundled book has no sync
backend. The payload build removed every backend row and the default backend,
set backend setup to manual, and tombstoned the built-in public defaults, so
none of them is added on open. It also removed the generator's wallet
`backend` and `source_file` keys. As a result:

- wallet sync fails closed with `backend_not_configured`;
- the desktop's title-bar **Outbound connections** dropdown lists three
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

A failed sync is recorded like in any book: that wallet's source turns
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
the user's current files (an absent file stays absent, so its default
applies; `preferences_seeded` says which were copied) and returns the
variables as `preference_environment`, which the desktop passes to the demo
daemon and must use for its own writes of these files. The user's offline
choice therefore
carries into the demo, while turning offline mode off, enabling external
agents, or turning on Privacy's "Fill in transaction details from the
wallet's backend" inside the demo never changes the user's own settings. Window
and UI preferences (theme, language) stay shared. The desktop never stores
the demo as the open book or remembers a demo route.

### AI providers

Providers, their keys and chats are stored in each book's database. The
first demo starts with only the seeded local defaults; a model is added in the
demo's **Settings → Assistant**, exactly as in a real book. Providers are not
copied from the user's books, so no key reference or remote acknowledgement
crosses from a real book into the demo.

What is set up in the demo stays set up there. `projects demo` carries the
newest earlier copy's `ai_providers`, `ai_provider_secret_refs` and
`ai_provider_checks` rows, and its `default_ai_provider` and seeded-provider
settings, into the new copy before it removes the earlier one (column by
column, so a copy migrated by another build still carries; a copy that cannot
be read only costs its providers, the output says
`ai_providers_carry_failed`, and the desktop shows a warning to set them up
again). It reports `ai_providers_carried`. Keys saved by a build before this
behaviour are in that copy's own keychain namespace and must be entered again
once. Chats and
everything else start fresh. **Reset demo** therefore keeps the demo's
providers, and **Leave demo** keeps the newest copy on disk for the next
**Try the demo** to carry them from. Keys the desktop keeps in the OS
keychain stay there: a demo copy's key references use one namespace for the
whole demo directory (`kassiber_paths::demo_copy_base`), so a carried provider
still finds its key, and that namespace is never a real book's. A key stored
in the provider row itself (set from the CLI, or where no OS credential store
is available) was already in the earlier copy's plaintext database and is
carried with its row. The earlier database is read only as a regular file
inside its copy, never through a symlink; a copy whose database is missing or
points elsewhere is a failed carry.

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

The book is compiled into the `kassiber` binary
(`crates/kassiber/assets/demo-book.sql.gz`, about 3.7 MB): a gzip'd SQL dump
that `flate2`, already a dependency, unpacks. Because CLI, daemon and MCP
server are one binary, every package carries it without a separate resource
file. The analysis index and AI tables are stripped; journals, rates, filed
reports and transaction graph references (`transaction_graph_cache`) are
kept. Attachment files travel in a staging table (`demo_payload_files`) that
`projects demo` extracts and drops.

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
