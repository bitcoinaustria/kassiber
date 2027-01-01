# Backends Reference

Kassiber syncs wallets through named backends. A backend is a local pointer to
an external indexer, node, or BTCPay instance that Kassiber uses to discover
transactions and balances.

Backends are stored canonically in SQLite.

- `<state-root>/projects/<project>/config/backends.env` or your chosen
  `--env-file` is still accepted as a project-local bootstrap / compatibility
  input for non-secret addressing fields (`KIND`, `URL`, `CHAIN`, `NETWORK`,
  `BATCH_SIZE`, `TIMEOUT`, `PARALLEL_WALLETS`, `INSECURE`, `CERTIFICATE`,
  `WALLETPREFIX`, `COOKIEFILE`, `KASSIBER_DEFAULT_BACKEND`)
- the `backends` table in SQLite is the long-term source of truth, and
  it is the only place secret-bearing fields (`TOKEN`, `PASSWORD`,
  `USERNAME`, `AUTH_HEADER`, plus the RPC aliases `RPCUSER` /
  `RPCPASSWORD`) should live once `kassiber secrets init` has put the
  database under SQLCipher
- native OS credential stores are not used for backend secrets in the current
  desktop secret-management slice; the AI-provider-key pilot is deliberately
  narrow, and backend tokens/auth headers/cookies/basic-auth remain
  SQLCipher-protected

Built-in defaults and dotenv-defined backends are imported into SQLite during
explicit bootstrap-import flows such as `kassiber init` or backend mutation
commands that need a canonical SQLite row. Read-only commands keep that
bootstrap config in memory only. Environment-only overrides stay ephemeral
unless you explicitly create the backend through the CLI.

## Built-in defaults

Without any user configuration, Kassiber currently ships these built-in names:

- `fulcrum` -> `electrum` -> `ssl://index.bitcoin-austria.at:50002`
- `mempool` -> `esplora` -> `https://mempool.bitcoin-austria.at/api`
- `liquid` -> `electrum` -> `ssl://les.bullbitcoin.com:995`
- `liquid-blockstream` -> `electrum` -> `ssl://blockstream.info:995`

`fulcrum` is the default for Bitcoin wallet sync. `mempool` remains the
built-in Esplora backend and the public explorer-link fallback. `liquid`
is the preferred built-in Liquid sync backend, while `liquid-blockstream`
is available as an alternate public Liquid Electrum endpoint.

The Connections step in desktop setup offers four choices and waits for an explicit selection.

- **My own node or server** is recommended. Enter an Electrum, Fulcrum,
  Esplora or Core endpoint. Selecting Bitcoin Core RPC fills in local
  mainnet settings when available. Testing the connection is a separate action.
  Electrum testing checks for Bitcoin mainnet with the same proxy and certificate
  settings as the saved backend. TLS verifies against system roots or the selected CA bundle.
  An incomplete proxy blocks testing and completion. Onion addresses require
  a proxy.
- **Run Bitcoin Core locally** sets up [managed Bitcoin Core](#managed-bitcoin-core).
- **Public servers** requires a choice in the **Server** menu. Bitcoin Austria
  enables `mempool` and `fulcrum`. Other options include
  Blockstream or Emzy Electrum, or the mempool.space
  or Blockstream Esplora API (the presets below marked for setup), each
  listed by operator and protocol. The chosen server
  is saved under its preset id and becomes the default; `mempool` and
  `fulcrum` are then recorded as removed. Desktop setup records unused
  Liquid presets as removed for either Bitcoin choice. The book stays in
  public mode, so explorer links use a chosen Explorer API, or else the
  public fallback.
- **Stay offline** enables offline mode for all books and the CLI. A fresh folder
  starts with no backends and no public explorer links. Existing folders
  retain their servers.

Custom and offline books stay in manual mode. Adding a backend later in
Settings does not restore the public presets. The first compatible Bitcoin
sync backend added to an offline book becomes its default.

The Liquid wallet form opens the Liquid server editor on request if there
is no compatible server. BullBitcoin and Blockstream remain available as
Liquid mainnet presets there. Saving one server leaves the other unconfigured.
Existing servers remain available in Settings → Liquid.

When adding a backend, Settings → Network offers a **Public servers** list
for the book's network. It only fills in the form; nothing is saved or
contacted until the user tests or saves it. The Bitcoin list:

| Book network | Electrum servers (all `ssl://`) |
| --- | --- |
| `main` | `index.bitcoin-austria.at:50002`, `electrum.blockstream.info:50002`, `electrum.emzy.de:50002`, `fulcrum.sethforprivacy.com:50002`, `bitcoin.lu.ke:50002`, `electrum.bitaroo.net:50002`, `blackie.c3-soft.com:57002` (plus the `mempool.bitcoin-austria.at`, `mempool.space` and `blockstream.info` Explorer APIs) |
| `test` (testnet3) | `electrum.blockstream.info:60002`, `testnet.aranguren.org:51002`, `blackie.c3-soft.com:57006` |
| `testnet4` | `mempool.space:40002` |
| `signet` | `mempool.space:60602` |

Mutinynet (`electrum.mutinynet.com:50002`) is a custom signet on the
public signet's genesis block, so it would pass the chain check for a
`signet` book. It is not listed while its TLS certificate is expired:
Kassiber refuses expired certificates, pinned or not, and the test says
the certificate has expired.

Some of these servers use a self-signed certificate. Kassiber ships the
certificates of `electrum.emzy.de`, `bitcoin.lu.ke`, `electrum.bitaroo.net`
and `testnet.aranguren.org` (`crates/chain/certificates/`), captured from
each server and pinned in tests, so they connect without a trust prompt. A
backend on one of those endpoints with no `CERTIFICATE` and no `INSECURE`
setting of its own accepts the shipped certificate exactly (in date, and
anchoring nothing it signed), or a chain the default trust accepts, so the
operator can move to a publicly trusted certificate. It syncs through
Kassiber's own Electrum client, which can pin it, rather than BDK. Any other
certificate fails with `tls_certificate_changed`; trusting it with the
[trust flow](#self-signed-certificates) pins it in the backend's
`CERTIFICATE`, which then takes precedence. `fulcrum.sethforprivacy.com` was unreachable when the others were
captured: its connection test fails with an untrusted certificate until you
trust it from the form. The form does not offer the unsafe **Disable TLS
certificate verification** switch for listed servers. For a server you do not
run, compare the fingerprint with one its operator publishes.

Regtest and Liquid testnet books get no list and need a custom backend.
In setup and Bitcoin settings, the Electrum Host field also accepts a pasted
endpoint when its transport and port agree with the separate controls.
A server that replies with HTTP on the Electrum port may have a web proxy
in front of it. Check the port and route the connection to the Electrum
listener. Keep certificate verification enabled.

WebSocket Electrum (`wss://`) endpoints are not offered because the
Electrum client speaks only `ssl://` and `tcp://`; c3-soft is listed with
its TLS port instead of its `wss://` one.

### Chain check

Testnet3, testnet4 and signet share address formats, so a server on the
wrong chain would otherwise only show up as a sync that fails or finds
nothing. When Settings tests an Electrum endpoint, it passes the
backend's `chain` and `network` to `ui.backends.electrum.test`. On the
same connection, after the version and banner, the test then reads
`server.features` and compares its `genesis_hash` with the network's
genesis block. For Bitcoin, if the server does not report a
`genesis_hash`, the test reads the height-0 header instead. A server on
another chain fails the test with `Wrong network: …` in the log, and so
does a server whose chain cannot be read. A network without a known
genesis block (Liquid testnet, Elements regtest) skips the check, and so
do callers that pass no `network`. The genesis table lives in
`kassiber_chain::genesis`.

### The 2026 chain split

In August 2026, nodes enforcing BIP110 rejected Bitcoin's block 961632 and
continued on their own chain, which later changed its proof of work. It kept
Bitcoin's genesis block, the network name `main` and the address formats, so
the genesis check passes on both. Some Bitcoin Knots releases follow it
(29.5.1 pins its blocks as checkpoints). Its history would book coins that do
not exist on Bitcoin, so Kassiber compares the server's block 961632 with
Bitcoin's and refuses any other with `backend_chain_split`
(`kassiber_chain::split`):

- a mainnet Bitcoin wallet sync from Bitcoin Core RPC, Electrum or Esplora,
  before any history is stored. The check runs on every sync, because a node
  can change sides when it is upgraded;
- a [holdings check](balance-checkpoints.md#checking-against-a-backend);
- the Bitcoin Core connection test, which reports the node as unusable, and
  the Electrum test when it knows the network is mainnet. Local file discovery
  cannot verify which chain a node serves.

It costs one block hash or header per wallet sync, sent to the backend being
synced. A server below that height is not checked: both chains share those
blocks. An Esplora server that cannot return the block fails the sync, which
can be retried. The Explorer API connection test only checks that the URL
answers, and explicit lookups (**Ask this backend**, graph lookups, chain
analysis) do not run the check. BTCPay and Lightning backends report through
their own servers and are not checked either.

## Useful commands

Inspect the merged backend view:

```bash
kassiber backends list
kassiber backends get mempool
```

Those inspection commands follow Kassiber's safe-to-record contract for
secret-bearing values: backend inspection returns an allowlisted safe view,
raw credentials and unknown config keys are suppressed, and credential
presence is exposed through `has_*` flags instead. If a backend URL contains
embedded credentials or query tokens, the displayed URL is sanitized before
it is emitted.

Create and manage SQLite-backed backends:

```bash
kassiber backends create myelectrum --kind electrum --url ssl://index.bitcoin-austria.at:50002
kassiber backends update myelectrum --display-name "Home Fulcrum"
kassiber backends update myelectrum --batch-size 50 --timeout 60
kassiber backends update myelectrum --parallel-wallets 4
kassiber backends update core --clear username --clear password --clear cookiefile
kassiber backends create core --kind bitcoinrpc --url http://127.0.0.1:8332 --cookiefile ~/.bitcoin/.cookie --wallet-prefix kassiber
kassiber backends set-default myelectrum
kassiber backends clear-default
kassiber backends delete myelectrum
kassiber backends trust-certificate myelectrum
```

Point a wallet at a named backend:

```bash
kassiber wallets create \
  --label donations \
  --kind address \
  --backend fulcrum \
  --address bc1qar0srrr7xfkvy5l643lydnw9re59gtzzwf5mdq
```

## Dotenv layout

The key pattern is:

- `KASSIBER_DEFAULT_BACKEND`
- `KASSIBER_BACKEND_<NAME>_<FIELD>`

Example:

```dotenv
KASSIBER_DEFAULT_BACKEND=fulcrum

KASSIBER_BACKEND_FULCRUM_KIND=electrum
KASSIBER_BACKEND_FULCRUM_CHAIN=bitcoin
KASSIBER_BACKEND_FULCRUM_NETWORK=main
KASSIBER_BACKEND_FULCRUM_URL=ssl://index.bitcoin-austria.at:50002

KASSIBER_BACKEND_MEMPOOL_KIND=esplora
KASSIBER_BACKEND_MEMPOOL_CHAIN=bitcoin
KASSIBER_BACKEND_MEMPOOL_NETWORK=main
KASSIBER_BACKEND_MEMPOOL_URL=https://mempool.bitcoin-austria.at/api

KASSIBER_BACKEND_LIQUID_KIND=electrum
KASSIBER_BACKEND_LIQUID_CHAIN=liquid
KASSIBER_BACKEND_LIQUID_NETWORK=liquidv1
KASSIBER_BACKEND_LIQUID_URL=ssl://les.bullbitcoin.com:995

KASSIBER_BACKEND_CORE_KIND=bitcoinrpc
KASSIBER_BACKEND_CORE_CHAIN=bitcoin
KASSIBER_BACKEND_CORE_NETWORK=main
KASSIBER_BACKEND_CORE_URL=http://127.0.0.1:8332
KASSIBER_BACKEND_CORE_COOKIEFILE=~/.bitcoin/.cookie
KASSIBER_BACKEND_CORE_WALLETPREFIX=kassiber
```

See [.env.example](../../.env.example) for a fuller template. Once imported,
use the `backends` CLI to inspect or edit the canonical SQLite rows.

Important runtime rules:

- read-only commands like `status`, `backends list`, and `backends get` do not import bootstrap-backed config into SQLite; `kassiber init` and backend mutation commands that need canonical bootstrap rows are the explicit bootstrap-import flows
- deleting a bootstrap-backed backend suppresses the built-in/default bootstrap copy; backends forced by `backends.env` or process variables must be removed there and the process restarted first
- deleting the active stored default atomically selects a remaining backend on the same chain that wallets can actually sync against, preferring a user-created one; manual mode may return to zero backends, while built-in mode keeps at least one
- `backends delete` refuses backends still referenced by wallets; reassign those wallets first
- `--display-name` changes the user-facing label without changing the stable backend name that wallets reference
- process-level `KASSIBER_BACKEND_*` overrides still win for the current process even when a backend has already been imported into SQLite
- config-backed auth fields can be scrubbed with `backends update --clear ...`; clearing removes the stored key from SQLite instead of leaving the old value behind

## Parallel wallet syncs

Syncing several wallets fetches them in waves. A wave runs at most 21
wallets, and at most the host's limit against any one backend host:

| Backend | Default wallets at once per host |
| --- | --- |
| Electrum on a public host | 1 |
| Esplora (including mempool and Liquid Esplora) on a public host | 2 |
| Server-assisted Silent Payments on a public `custom` HTTP backend | 2 |
| Bitcoin Core RPC, or any backend on a private host | 6 |

A private host is loopback, a private, link-local, unique-local or shared
(CGNAT, tailnet) address, a single-label name, or a name ending in `.local`,
`.localhost`, `.lan`, `.home.arpa` or `.internal`. Kassiber decides this from
the configured host text and never resolves it. Every other host counts as
public, including an onion service.

Set `parallel_wallets` (1 to 21) on a backend to override its default: the
desktop backend form's **Wallets at once** choice (**Automatic** returns to
the default), `backends create|update --parallel-wallets N`,
`--clear parallel-wallets` to return to the default, `KASSIBER_BACKEND_<NAME>_PARALLEL_WALLETS` in an env
file, or `config.parallel_wallets` in the daemon's `ui.backends.create` and
`ui.backends.update`. Raise it for a server you run yourself or one whose
operator allows it. A value outside 1 to 21 is refused when saved; one that
reaches a sync another way (a hand-edited env file) counts as 1.

The limit belongs to the host, not the backend entry. Backends that name the
same host, through another name, kind, port or proxy, share one limit: the
smallest among the wallets that use that host in this sync. Equivalent IP
address spellings share a limit. Reading a local scanner file uses no host
slot. Two different host names for one server (a DNS alias, or `localhost`
beside `127.0.0.1`) count as separate hosts. Wallets on unrelated hosts share a
wave up to the 21-wallet bound, and each host's wallets keep their order.

The limit holds within one sync run. Runs in separate processes, or for
different books at the same time, are not counted against each other. Inside
one process, Esplora and other HTTP reads also share a per-host cap of eight
requests in flight, whichever sync or wallet sends them; Electrum connections
have no process-wide cap. A single wallet's own requests are not limited by
`parallel_wallets`: Esplora discovery runs up to `batch_size` requests at
once, at most eight.

## Supported backend kinds

Current backend kinds:

- `mempool`
- `esplora`
- `electrum`
- `bitcoinrpc`
- `btcpay`
- `lnd`
- `coreln`
- `liquid-esplora`
- `custom`

`liquid-esplora` remains supported for explicit Explorer API backends, but
the bundled Liquid defaults use Electrum because Liquid history refresh is
faster through those servers.

Supported watch-only Bitcoin descriptors on Esplora/Electrum are observed by
BDK 3.2.1; supported confidential Liquid descriptors are observed by LWK
0.20.0. Selection is capability-based and happens before connection. Backends
requiring transport features the pinned binding cannot express (for example a
Liquid SOCKS proxy, custom CA, Esplora authorization, or non-default Electrum
timeout) use an explicitly named compatibility observer. A dependency runtime
failure never retries through that path. The complete matrix and removal
conditions are in [Chain observers](chain-observers.md).

Observer state is derived and versioned. An ordinary refresh fails closed with
`observer_state_rebuild_required` when it encounters an unknown/newer state,
coverage, or LWK opaque-value namespace. A forced/full refresh reconstructs the
dependency state in memory and replaces it only in the successful atomic apply;
it does not pre-delete transactions, notes, attachments, review history, or
custody interpretations.

An ordinary `wallets sync` reuses the wallet's persisted freshness checkpoint:
scripts whose backend status is unchanged since the last sync are skipped and
their records are not re-emitted. That means a plain resync will not restore
transaction rows that were removed locally while the chain view stayed
unchanged. `wallets sync --force-full` ignores the stored checkpoint's scan
caches and replays the full backend history; it keeps only Esplora history
memberships and each dependency observer's persisted tip height and canonical
txids, so a backend behind the book is refused with `backend_tip_behind`
instead of retracting newer transactions. It is the repair path whenever local rows
may have diverged from an unchanged-chain checkpoint (the desktop app's
forced-full refresh is the same path).

Syncing all wallets (`wallets sync --all`, the desktop's Sync) skips retired
(`deprecated`; the desktop calls them archived) wallets only for ongoing syncs. A retired wallet whose history
the book has not imported, because it never synced or "Reset book data"
cleared its last sync time, is included until it syncs once (that sync also
re-binds the decisions the reset kept, see [book reset](book-reset.md)); `--all
--force-full` always includes retired wallets. A single wallet named with
`--wallet` always syncs.

Common fields:

- `KIND`
- `URL`
- `TIMEOUT`
- `PARALLEL_WALLETS` ([parallel wallet syncs](#parallel-wallet-syncs))
- `CHAIN`
- `NETWORK`
- `DISPLAY_NAME`

Electrum-specific fields:

- `BATCH_SIZE`
- `INSECURE`

Bitcoin transactions synced through an Electrum backend persist their decoded
graph in `transactions.raw_json` with inline prevouts (Esplora-shaped
`scriptpubkey`/`value` outputs) plus a `_kassiber_electrum_graph` marker object
recording the shape kind and version. The marker lets unchanged-chain resyncs
reuse the stored graph instead of re-fetching transaction bodies; external
tooling that parses `raw_json` should ignore the marker key.

Bitcoin Core-specific fields:

- `USERNAME`
- `PASSWORD`
- `COOKIEFILE`
- `WALLETPREFIX`

BTCPay-specific fields:

- `TOKEN`

LND-specific fields:

- `TOKEN` stores the read-only macaroon as hex
- `CERTIFICATE` stores either a path to `tls.cert` or PEM contents
- `INSECURE` is available for local/self-signed testing when you deliberately
  trust the endpoint

Create a read-only LND backend without putting the macaroon in shell history:

```bash
xxd -p -c 256 readonly.macaroon | \
  kassiber backends create lnd --kind lnd \
    --url https://127.0.0.1:8080 \
    --certificate ~/.lnd/tls.cert \
    --token-stdin
```

Core Lightning-specific fields:

- `LIGHTNING_CLI`
- `LIGHTNING_DIR`
- `RPC_FILE`

A Core Lightning backend with a `TOKEN` (rune), a `COMMANDO_PEER_ID`, or a
`cln://commando` URL is refused; see
[Core Lightning read-only sync](#core-lightning-read-only-sync).

Both Lightning adapters expose the desktop node snapshot via
`ui.connections.node.snapshot`. The adapters are strictly read-only: they
call `getinfo`, channel and balance endpoints, forwarding history,
payments, invoices, the fee report and, in LND's wallet sync, the node
wallet's transactions, but never open, close, or pay. What a node earned
and cost is computed from the synced book without contacting it
([Lightning result](lightning-opsec.md#the-lightning-result)).
Adapters drop preimages, encoded bolt11 strings, onion route hops,
route hints, and `failure_source_pubkey` before any payload reaches the
local DB. Private channels surface with `peer_pubkey=null` by default.

BTCPay backends serve two separate Kassiber flows, described in
[BTCPay Server](#btcpay-server-greenfield-api): wallet-history import for store
wallets and merchant provenance (invoices, payments, refunds, payouts) that
explains transactions without adding balances.

`bitcoinrpc` supports Bitcoin descriptor/xpub/address wallet refresh. For
descriptor/xpub wallets Kassiber imports ranged watch-only descriptors into a
dedicated Core wallet; that import is a backend mutation and may trigger Core's
blocking rescan. Use the wallet's real `--birthday` date to bound that rescan.
For a pruned node, a birthday is required before Kassiber imports new watch
targets or starts a full rescan. The probe reports Core's approximate earliest
retained date and the two-hour timestamp safety window, but it does not guess a
rescan height from raw block timestamps: those timestamps are not monotonic and
Core's cumulative max-time index is not exposed over RPC. The actual
`importdescriptors` / `importmulti` rescan is authoritative. If Core reports
that required blocks are unavailable, the operation fails closed and directs
the user to an unpruned Core node or archival backend. Do not move the birthday
forward merely to bypass that result, because doing so can silently omit older
wallet activity.

Kassiber writes a local history attestation only after Core successfully
completes that import/rescan. Core watch membership alone is not enough: an
import can leave a target watched even if its rescan failed. A missing or stale
attestation therefore forces a re-import, including for already-watched address
wallets. Once the attestation matches the backend, Core wallet, birthday, and
target set, ordinary incremental refresh can continue without rescanning. A
full rescan clears that fast path; descriptor range expansion, birthday/target
changes, or recreation of Core's Kassiber watch wallet also require a new
successful attestation. The desktop setup shows the retained horizon, requires
a birthday when scanning a pruned node, and makes clear that Core verifies
coverage during the scan. Creating the Kassiber wallet without scanning remains
available.

Select **Bitcoin Core RPC** in setup or **Settings → Bitcoin**, or add a
Bitcoin Core source. Kassiber suggests the local URL and **Cookie file**.
Mainnet uses `http://127.0.0.1:8332`. Other networks use their own ports
and cookie subfolders, for example `signet/.cookie` on port 38332.
Choose the data folder to fill in the path even when the file is hidden,
select the file itself, or enter its full path including `.cookie`.
Kassiber stores the path and reads the first line as `username:password`
when connecting. The password changes when Core restarts. There is no need
to copy `__cookie__` or the password. A stored path stays hidden on edit.
Switching to username and password replaces the saved path. Cookie files
require a direct loopback connection without a proxy.

When you select Core, the desktop checks for a cookie file and reads
`bitcoin.conf` RPC settings in `~/Library/Application Support/Bitcoin` on macOS,
`%APPDATA%\Bitcoin` or `%LOCALAPPDATA%\Bitcoin` on Windows, and `~/.bitcoin`
on every platform. A `datadir=` in that `bitcoin.conf` is followed. Choosing
a data folder searches it instead, including on an external drive.
This fills in the form without reading the cookie contents or contacting
any server. Outside the default folders, the desktop accepts a
cookie only when it is named `.cookie` and lies beside the node's `blocks` and
`chainstate` folders, because its content is sent to the backend's URL (always
this computer). Editing such a backend needs the drive connected.

An explicit connection test checks reachability, peer/sync state, wallet
RPC support, and BIP158 block-filter availability. Block filters are reported
for operator visibility; descriptor sync does not require `blockfilterindex=1`.

The backend CLI now accepts the common backend-specific knobs directly:

- `--insecure` for Electrum TLS bypass testing against servers you control
- `--certificate` for a verified custom CA bundle, or a pinned server
  certificate, on HTTPS/Electrum backends; LND also accepts its `tls.cert`
  path or PEM contents. For your own server's self-signed certificate, prefer
  [`backends trust-certificate`](#self-signed-certificates), which fetches it
  and shows its fingerprint for you to confirm
- `--cookiefile` or `--username` / `--password` for Bitcoin Core RPC auth
- `--wallet-prefix` for Bitcoin Core watch-only wallet naming
- `--lightning-cli`, `--lightning-dir`, and `--rpc-file` for Core
  Lightning (`--commando-peer-id` is still stored, but sync refuses it)

### Core Lightning read-only sync

Core Lightning node sync is intentionally read-only from Kassiber's side.
The adapter only calls `getinfo`, `bkpr-list*`, and a curated subset of
`list*` RPC methods; it never calls payment, invoice creation, channel
mutation, wallet mutation, or signing methods, and the allowlist in
`CLN_ALLOWED_METHODS` rejects any unsupported method at the transport
boundary even if the rune would permit it.

Kassiber reaches the node by running `lightning-cli` against a local
`lightning-rpc` socket, either directly or through a `lightning_cli` wrapper
you control (for example one that runs `lightning-cli` inside a container):

```bash
kassiber backends create cln \
  --kind coreln \
  --url cln://local \
  --lightning-dir ~/.lightning \
  --network bitcoin

kassiber wallets create \
  --label routing-node \
  --kind coreln \
  --backend cln

kassiber wallets sync --wallet routing-node
kassiber reports lightning-profitability --connection routing-node
kassiber reports export-lightning-profitability-csv \
  --connection routing-node --start 2026-01-01 --end 2026-12-31 \
  --file /tmp/kassiber-lightning-profitability.csv
```

Local RPC access is not least-privilege on its own: the method allowlist
above is what keeps Kassiber read-only.

Commando connections are refused. `lightning-cli` accepts a commando rune
only on its command line (`--commando=peerid:rune`), where every local user
can read it from the process list (`ps`, `/proc/<pid>/cmdline`), and it
documents no config-file, environment, or stdin form. A backend with a rune
(`TOKEN`), a `COMMANDO_PEER_ID`, or a `cln://commando` URL therefore fails
with a `validation` error before `lightning-cli` is started. Earlier versions
passed `--commando-peer=`/`--commando-rune=`, flags `lightning-cli` does not
have, so no commando setup ever worked. Clear the rune and peer
(`backends update cln --clear token --clear commando-peer-id --url cln://local`)
to switch to the local path. Remote nodes would need a native commando client
(tracked in [`TODO.md`](../../TODO.md)).

In the desktop app, add Core Lightning from Settings -> Sync backends.
The Core Lightning form asks only for local access (lightning-dir,
rpc-file, or a `lightning-cli` path or wrapper), stores the backend, and
creates the matching read-only node connection so normal wallet sync can
refresh it. An existing commando backend is marked unsupported in the
backend list with the same hint; saving it in the form switches it to local
RPC and removes the stored rune and commando peer.

Persisted CLN records follow the discard policy in
[lightning-opsec.md](lightning-opsec.md): forwards are aggregated to
day-per-channel rows (no per-forward log of "X paid Y through me"),
balance snapshots are daily-bucketed (no fresh row per sync), invoice
events from `bkpr-listincome` become wallet transactions (routed events
do not, avoiding the double-count with the per-forward aggregate), and
no raw RPC payloads are stored on disk. The bookkeeper leaves a circular
rebalance out of its income, so the invoice the node paid itself becomes the
receive side: the two rows pair by payment hash and only the routing fee is
spent.

### BTCPay Server (Greenfield API)

Kassiber reads BTCPay Server through read-only Greenfield `GET` requests. It
never creates invoices or payouts, changes a store, or reads payment-method
configuration (derivation schemes and Lightning connection strings stay in
BTCPay). Each saved `btcpay` backend is one server URL plus one API key.

On HTTP 429, 502, 503 or 504, Kassiber retries just the failed read up to
twice. The waits follow a numeric `Retry-After` when present and must fit
both 20 seconds in total for that read and the original action deadline.
Permission errors go straight to the store-specific guidance.

#### 1. Create an API key

| Preset | Permission | What Kassiber can do |
| --- | --- | --- |
| `read_only` | `btcpay.store.canviewstoresettings`, `btcpay.store.canviewwallet` | Stores, enabled payment methods, invoices and payments, payment requests, refunds and payouts, and the on-chain address preview used to recognise which wallet a store pays into. On BTCPay Server 2.4 and later also each store's on-chain wallet history. Enough for Lightning and plugin payment ledgers and for stores whose wallet you already track. The key cannot change the store. |
| `wallet_history` | `btcpay.store.canmodifystoresettings` | For BTCPay Server 2.3 and earlier: everything above plus each store's on-chain wallet as BTCPay records it, with labels, comments, and payout fees. These versions expose wallet history only under this permission, which can also change the store, including where it receives payments. |

BTCPay Server 2.4 moved the wallet address preview and wallet history from
`canviewstoresettings` and `canmodifystoresettings` to the read-only
`btcpay.store.canviewwallet` ("View wallets"). A key from the old read-only
preset gets `preview_error: missing_permission` and no detected network on
2.4; recreate it with the read-only preset. Earlier servers drop the unknown
`canviewwallet` from the authorize page, so one read-only link works on both.
`canmodifystoresettings` still includes `canviewwallet` on 2.4, so existing
wallet-history keys keep working.

`kassiber btcpay key-url --server-url https://btcpay.example.com [--preset
read_only] [--scope all|single] [--store-id ID]` prints the permissions, manual
steps, and a pre-filled `/api-keys/authorize` link; it makes no network
request. The desktop **Open BTCPay to create this key** button opens the same
link in your browser, where you sign in and approve; BTCPay then shows the new
key on its API Keys page. Paste it into the desktop form, or pipe it into
`backends create --kind btcpay --token-stdin`.

BTCPay's authorize page grants a store permission either on all stores or on
exactly one store it asks you to pick. `--scope all` (the default for
`read_only`) gives one key for every store, including stores added later;
`--scope single` (the default for `wallet_history`) limits the key to one
store. `--store-id` pins the permission to named stores.
URLs pasted from the browser are normalised: a trailing `/api/v1`, store page,
or slash is removed.

#### 2. Inspect the key and stores

Use HTTPS for a remote BTCPay server, including one on your LAN. For
HTTP, Kassiber accepts loopback addresses and onion services reached
through Tor on this computer. A remote HTTP server or remote proxy on
an HTTP route is refused before sending the key, including for saved
connections and wallet syncs.

`kassiber btcpay inspect --backend NAME` (desktop: **Check key and stores**)
reads the server version and sync state, the key's own permissions, every
visible store, its enabled payment methods, and the first receive addresses of
each on-chain store wallet. It reports:

- the key's scope (all stores or selected stores) and risk
  (`read_only`, `can_write`, `can_modify_store`, `server_admin`), plus any
  permission broader than Kassiber needs;
- per store, which capabilities the key grants and which permissions are
  missing;
- per payment method, its rail and a recommendation, see below;
- stores that pay into the same wallet (same address preview), existing
  wallets Kassiber already tracks for a store (local ownership match of the
  preview addresses), other saved keys for the same server, the detected
  network and transport.

The preview addresses are only used in memory; the plan carries an opaque
`wallet_fingerprint`.

#### 3. Import stores

In the desktop, check the stores you want and choose **Import stores**.
A single eligible store starts checked. Kassiber uses the available history
for each supported method and adds invoices, payments and payouts where
the key permits. If the receive addresses match a wallet you already track,
Kassiber links it. A store using Bark for Lightning needs just one Bark
balance. The Lightning and LNURL records describe payments into that wallet.

**Advanced settings** lets you change a recommendation or turn off the
wallet refresh. With multiple stores, expand the relevant store there.
The following table explains the advanced options and CLI routes.

| Action | Use it for |
| --- | --- |
| `wallet_source` | Import BTCPay's confirmed on-chain wallet history as a Kassiber wallet. Needs the `wallet_history` key. Comments become notes, labels become tags, and payout fees are booked as fees. Also imports a store's whole [Bark wallet](#bark-wallets-btc-ark) when its plugin serves wallet history. |
| `existing_wallet` | The store pays into a wallet you already track (descriptor, xpub, Liquid). The wallet keeps its own chain sync; BTCPay adds invoice provenance and, with a history key, labels and comments. Recommended automatically when the preview addresses belong to that wallet. |
| `payment_ledger` | The store settles into something Kassiber cannot watch: a Lightning node or wallet, a plugin rail, or a layer-two wallet. BTCPay's settled payments and completed payouts become the wallet's balance. Recommended for Lightning when no Lightning node is connected to the book, and for bitcoin plugin rails. |
| `provenance_only` | Keep invoices, payments, and payouts only. Used when a connected Lightning node already books the payments, for a store that shares a wallet already imported through another store, or with a read-only key for an on-chain wallet Kassiber does not track yet. |
| `skip` | Ignore, or remove a previous route. Non-bitcoin assets are skipped. |

`kassiber btcpay setup --backend NAME --label LABEL --recommended` applies the
suggested plan; `--route STORE[:METHOD]=ACTION[@WALLET]` overrides single
payment methods and `--dry-run` shows the routes without writing. The desktop
applies the same plan through `ui.connections.btcpay.create`. Both check
the current book for duplicate wallets and payment ledgers while holding
the write lock. Repeating a wallet import for the same backend, store and
payment method reuses the existing wallet. If a different route claims the
same wallet fingerprint, the second import sees the first one's changes
and refuses the duplicate.
If a key cannot read on-chain history, use a wallet-history key or
link a wallet you already track.

#### Multiple stores and keys

- In the desktop, open **Add source → BTCPay Server**, select a saved instance or
  enter a new one and press **Check key and stores**. Each batch uses one
  server and API key. Use **Change server** to start a fresh selection.
  Changing a new server URL clears the pasted key. Saved instances show
  the server host and backend name when both are available.
  When the key lists several stores,
  check the ones to set up together. Search by name, store ID, wallet
  or payment method. **Select matches** and **Clear matches** apply across all pages.
  Checking a search result selects the whole store. For example, a search
  for Lightning can also find stores with on-chain payments.
- **Review selected** lists the entire batch. Pending link removals stay
  visible in both views. Under **Advanced settings**, **Edit selected stores together**
  can link eligible new on-chain methods to a tracked wallet on the same
  chain. Choose a wallet only if it receives those payments. This leaves
  recognised wallets and existing links alone. The records-only option
  keeps invoices and payouts for eligible new methods, including recognised
  wallets, without adding a balance or pairing those methods. Expand a row
  to review or adjust the result before saving.
- The import button counts checked stores even when a search hides them.
  Unchecked stores keep their current setup. Choose
  **Wallets & sources → Stores**, then **Manage** to unlink
  an existing wallet. **Remove link** in setup can stop an invoice-only
  route. **Leave unchanged** omits an existing wallet source or payment
  ledger from the batch. Archive or delete those wallets in **Wallets &
  sources**. If store names repeat in the list, new wallet labels include
  the store ID. The core avoids names already taken in the book or reserved
  by the same batch when generating a label. Explicit label conflicts still
  stop setup.
  Existing wallet links use the wallet ID when saved again, so renaming a
  wallet cannot redirect its stores to another wallet with the old name.
  Eligible on-chain wallets include Wasabi, Samourai and Ledger Live file
  wallets on the matching chain. A saved store name updates the other
  mappings of that same store and backend. A name change alone keeps
  the wallet's sync checkpoint and UTXO inventory intact.
- **Import stores** refreshes affected wallets, including other stores already
  mapped to a shared wallet. Turn off **Refresh wallets after setup** to save
  the routes and fetch available invoices and payouts
  without refreshing booked wallets.
  If some stores cannot supply payouts, the result flags the payout count
  as incomplete.
- In **Wallets & sources**, each wallet appears once by default.
  **Stores** groups stores by saved backend and store ID.
  With multiple backends, **Filters → BTCPay server** narrows the list.
  The filter contacts no server. When two servers return the same
  wallet fingerprint, the core refuses a second wallet source even if the
  store IDs and payment methods match. If an older book already has both
  sources, `--recommended` leaves the conflicting source untouched and
  applies eligible routes for other stores.
- A second key for the same server (for example one per store owner, or a
  wallet-history key scoped to one store) is saved as another backend. The plan
  lists `sibling_backends` and flags stores already imported through another
  key, so a store wallet is never imported twice.
- Stores sharing one wallet are imported once: the first eligible checked store (by name) takes
  the wallet source or mapping and the others keep provenance, or all of them
  map onto the same tracked wallet.
- Rotate a key with `backends update NAME --token-stdin`; routes reference the
  backend name, and provenance records are keyed by store id, not by key.

#### Payment methods and plugins

| Payment method | Kassiber behaviour |
| --- | --- |
| `BTC-CHAIN`, `LBTC-CHAIN` | Wallet source, mapping, or provenance. BTCPay 1.x ids (`BTC`) are accepted. |
| `BTC-LN` | Payment ledger, or provenance when the node that receives the payments (LND, Core Lightning) is connected to the book; Kassiber then links BTCPay payments to it by payment hash. Plugin wallets behind `BTC-LN` (Boltz → Liquid, Breez, Blink, Strike, Nostr Wallet Connect, …) usually cannot be watched, so the ledger is the balance source. |
| `BTC-LNURL` (LNURL, Lightning Address) | Same as `BTC-LN`, booked in the same Lightning ledger for the store. |
| `BTC-ARK` (Bark plugin; `BARK` before plugin 0.10) | [Bark wallet](#bark-wallets-btc-ark) import with plugin 0.10 or later and a key that can view the wallet; payment ledger otherwise. |
| `CASHU` (Cashu plugin, BTCNutServer; shown as `BTC-CASHU`) | [Payment ledger or provenance](#cashu-ecash), depending on where the store's ecash ends up. |
| Other `BTC-…` plugin rails | Payment ledger, one per rail. |
| Plugin rails in an unknown currency, altcoins, and Liquid assets (`ARKADE`, `XMR-CHAIN`, `USDT-CHAIN`, …) | Provenance or skipped; Kassiber books only payments it can confirm are bitcoin. |

#### Payment ledgers

A payment ledger is a wallet whose rows come from BTCPay's records: each
settled invoice payment is a receipt and each completed payout or refund a
send, identified by its provenance key so reruns update rows in place and
commercial links match exactly. A settled receipt can take the explicit
payment rate during sync. Review the suggested link to classify income.

- The ledger sees only what passes through BTCPay. Withdrawals from the node
  or wallet outside BTCPay (closing channels, sweeping to cold storage) need
  their own record, for example a transfer to the receiving wallet.
- Lightning routing fees of payouts are not reported by BTCPay; the payout
  amount is booked.
- A payment another connected wallet already books by payment hash in the
  same direction, such as the store's own LND node, is held back and reported
  as `held_tracked_elsewhere` instead of being counted twice. A payment from
  your own wallet into your store books outbound there and inbound in the
  ledger, which is a transfer, not a duplicate. If such a wallet is connected
  after the ledger already booked those payments, the ledger sync stops with a
  `conflict` naming that wallet until you exclude the ledger's copies or
  archive the ledger and keep the store's Lightning invoices as provenance.
- The ledger needs to read payouts as well as invoices; without payouts it
  would overstate the balance, so setup does not offer it and the sync refuses.
- Pending payments are reported as `pending` and booked once they settle.
- A ledger sync fails when BTCPay cannot be read, instead of booking from old
  records.

#### Cashu ecash

The Cashu plugin (BTCNutServer), which point-of-sale apps such as
[Numo](https://github.com/cashubtc/Numo) use, names its payment method plain
`CASHU` and records every payment in BTC. Kassiber's id for it is `BTC-CASHU`;
`CASHU` is accepted wherever a payment method is named.

The plugin's payment mode decides who holds the money. Inspection reads it
once per store with Cashu enabled (`GET /api/v1/stores/{store}/cashu`,
readable with the read-only key) and reports it as `cashu_mode`:

| `cashu_mode` | Plugin mode | Default |
| --- | --- | --- |
| `held` | Trusted Mints Only | Payment ledger: the ecash stays in BTCPay's Cashu wallet. |
| `lightning` | Hold When Trusted, Auto Convert | Payment ledger, unless the book tracks a Lightning wallet or the store's Bark wallet: then provenance, because converted ecash arrives there too. |
| `unknown` | The plugin or the key does not say | As `lightning`. |

BTCPay names no payment hash for converted ecash, so Kassiber cannot match
such a payment to the Lightning receipt. When a wallet is linked to the
store's Lightning, or its Bark wallet is imported, setup does not offer the
ledger in the last two modes, and a ledger that already exists stops with
`conflict` (`cashu_lightning_tracked`) unless the store is or was known to
keep its ecash. Each such sync asks for the mode again. A ledger
chosen by hand in the last two modes books beside a Lightning wallet that is
tracked but not linked to the store.

The mode says nothing about the past: a store that keeps its ecash now may
have converted it before. Beside a tracked Lightning wallet, a ledger
therefore books only from a date on, `cashu_held_since` in the wallet's
configuration. It is the first sync that saw `held`. Earlier payments stay
records and are counted in the sync's `ledger.held_before_cashu_date`. If you
know since when the store keeps its ecash, state it:

```sh
kassiber wallets update --wallet "Kiosk" --config '{"cashu_held_since": "2026-01-01"}'
```

- Payments a ledger booked before a Lightning wallet was linked to the store
  stop the next sync (`cashu_history_unproven`) until the date is stated or
  they are excluded.
- When a sync sees the store convert, it keeps what is booked and holds back
  everything new (`ledger.cashu_mode`). Booking resumes from the first sync
  that sees the store keep its ecash again. A change and return between two
  syncs is not seen.
- With Hold When Trusted and a tracked Lightning wallet, the ecash the store
  keeps is not in any balance: BTCPay does not say which payments it kept.
- Ecash exported from BTCPay's Cashu wallet is not reported to a read-only
  key. Record it as a transfer or a spend.
- The converted amount can be less than the payment by the mint's and
  Lightning's fees.
- The invoice record names the items of a Numo basket. Numo creates its
  invoices in sats, so BTCPay states no fiat rate; for a sale of items the
  rate Numo converted the price at is in the basket, and
  [prices the receipt](imports.md#btcpay-receipt-pricing). A sale typed on the
  keypad has no basket and takes the market rate.
- Kassiber never becomes the ecash wallet. It reads no token or balance from
  the plugin, asks no mint, and holds no Cashu seed; it only books what
  BTCPay reports as paid.

The behaviour above was read from the plugin's source (`70fdcfd`,
2026-11-29), not recorded from a live server.

#### Coins of a BTCPay wallet

Every sync of a store's on-chain wallet (a `wallet_source`) reads its current
coins right after the history: one
`GET …/payment-methods/{method}/wallet/utxos`, which the key that reads the
history may read too. No xpub is needed. The desktop's **Coins** tab and
`ui.wallets.utxos` show them; opening the tab sends nothing.

- The coins are shown and nothing else. They live in tables of their own
  (`btcpay_coin_reads`, `btcpay_coins`), never in `wallet_utxos`, which the
  journals read as ownership evidence. No journal, tax or custody decision
  reads them, and storing them does not make a report stale.
- Outpoint, amount, address, receive/change branch and index, confirmations
  and BTCPay's timestamp are kept. Its comments and labels are not.
- A list Kassiber cannot check completely is refused as a whole.
- A failed list never fails the sync. The last coins stay, the tab says from
  when they are, and offers the step that helps: refresh, or replace the key.
  The sync reports `coins` with `status`, and `count` or `reason`
  (`permission`, `not_served`, `unreadable`, `unreachable`; an HTTP error of the
  server or its proxy is `unreachable`).
- Changing the wallet's store or the BTCPay connection drops the stored coins
  until the next sync.
- The balance comparison leaves BTCPay coins out: the imported history holds
  only confirmed transactions, while the list already reflects unconfirmed ones.
- Bark wallets and payment ledgers have no coins to list, and a wallet whose
  history comes from BTCPay only as [provenance](#btcpay) reads its coins from
  its own server as before.

#### Bark wallets (BTC-ARK)

The Bark plugin settles Ark payments, and Lightning payments it receives, into
the store's Bark wallet. From plugin 0.10 it serves that whole wallet at the
standard wallet-history path (`/payment-methods/BTC-ARK/wallet/transactions`)
to a key with `btcpay.store.canviewwallet`, which the read-only preset
includes. Inspection asks `/payment-methods/BTC-ARK/wallet` once per store to
tell such plugins from older ones; setup then recommends a `wallet_source`.
Older plugins, stores without Bark set up, and keys that cannot view the
wallet keep a payment ledger.

When Ark checkout is off, a Bark-capable server may list only Lightning or
LNURL even though Bark still settles those payments. The explicit setup
inspection checks for the store's Bark wallet if the key can view it. When
history is available, recommended setup imports the full wallet so later
sweeps can be reconciled with the receiving wallet. The recommended plan
keeps Lightning invoices as provenance whether Ark checkout is on or off.
An unreadable response from an unlisted wallet leaves its history availability
unknown and adds a warning for that store. Setup can still use the other results.
With Ark checkout on and no wallet history, the recommended plan books Ark
and Lightning through their own payment ledgers when both methods are enabled
and Lightning is not already tracked. Setup refuses to add a Bark history
source alongside a Lightning ledger in the same plan.
If a separate wallet settles some of the store's Lightning payments, sync
Bark first, then add a Lightning ledger for the separate wallet.
If Ark checkout is off and barkd is temporarily unreachable, the default
plan follows the listed Lightning methods. Setup still offers a Bark payment
ledger that can switch to wallet history later.
A store that already has a Lightning payment ledger, including an archived
ledger, needs a reviewed conversion before setup can add a Bark history
source. Its Bark payment ledger continues to book Ark payments until that
review and reports `lightning_ledger_review_required` on sync.

**Repairing a Lightning ledger when Bark receives the payments.** Open
**Add connection → BTCPay Server**, select the saved instance, choose
**Check key and stores**, then choose **Review switch to Bark** beside the store.
Check the wallet names and payment count. **Confirm and sync Bark** fetches
the store's invoices, payouts and full Bark history. It applies only this
switch. As with other explicit imports, the local journal step uses available
prices and matches verified transfers if journal processing is enabled.
If the receiving wallet lacks the sweep, refresh that wallet too.
If you already watch that wallet by descriptor, use
**Advanced settings** to check or change the on-chain mapping. BTCPay's address
preview can identify that wallet without importing its descriptor.

The CLI offers the same review. Replace `STORE` and use the returned
`bark_conversion.id` for `ID` in the second command.

```sh
kassiber btcpay setup --backend shop --label Shop --route STORE:BTC-ARK=convert_bark --dry-run
kassiber btcpay setup --backend shop --label Shop --route STORE:BTC-ARK=convert_bark@ID
```

With a single Lightning ledger the wallet keeps its name and switches to
Bark history. With both ledgers, the Bark wallet keeps its name, matching
Lightning rows move there and the empty Lightning ledger is archived.
Lightning invoices remain available for matching. See [BTCPay orders and
spends](source-of-funds-review.md#btcpay-orders-and-spends) to trace a payment
to a supplier or exchange. Payment IDs, notes and
tags stay with the original transactions. The switch requires active ledgers
under the same key without excluded rows, file imports or competing routes.
After a book reset, resync the original wallets first so saved decisions can
reattach. The switch checks settled payments and completed payouts, including
those first discovered during the switch. Missing, ambiguous or mismatched
payments and changes that would invalidate
bound evidence stop the switch. If a concurrent refresh changes stored
invoices, payments, payouts or Bark history during the read, the switch
stops and preserves that refresh. The same check prevents an older invoice
refresh from overwriting records saved by the switch. No ledgers change
on failure. A changed
book or setup can require a new review. Recommended setup never performs
this conversion.

For Bark or Lightning balance routes without address evidence, an unbound
book can use mainnet or regtest supplied with inline setup, or regtest from
a saved connection. Saved mainnet values can come from older setup defaults,
so those values leave the route's network implicit unless there is address
evidence or the route names its network. Setup refuses a
testnet3, testnet4 or signet balance route because BTCPay cannot tell those
networks apart. A bound book keeps its network when a route omits it.

When a new payment shifts the page boundaries and two Bark pages repeat an
identical movement, Kassiber restarts the history read once within the same
time and page limits. A second overlap, conflicting copies or a change to a
booked amount, direction or fee stops the import and leaves the wallet
checkpoint unchanged. This includes a booked movement that changes to zero.
A new row with zero amount and zero fee adds no transaction.

Kassiber books every final row (BTCPay `Confirmed`) so that the booked effect
equals the row's `amount`, the signed change of the wallet's balance with the
fee included, to the msat:

- receives (`ark-receive`, `lightning-receive`, `onchain-receive`) book their
  gross amount (`amount + fee`) inbound and the fee as a fee-only row;
- sends (`ark-send`, `lightning-send`, `offboard`, `send-onchain`,
  `onchain-send`, an `exit` claimed outside the wallet) book the principal
  (`-amount - fee`) outbound with the fee;
- rows whose amount is only their fee (`refresh`, `board`, `exit-fee`,
  `exit-claim`, `onchain-internal`, an offboard into the wallet's own on-chain
  part) book one fee-only row.

An `unknown` kind, an inflow on a send kind, a fee larger than the amount, or a
fee without an amount stops the sync with `bark_row_unsupported` before
anything is booked. A row that pays an invoice (by VTXO outpoint, Lightning
payment hash, or a pre-0.10 `{invoice}#ark-movement-N-I` payment with the
row's invoice label, the payment amount telling apart the VTXOs of one
movement) or a payout (by payment hash or transaction) is booked under that
payment's provenance key, so it links exactly; other rows are booked as
`btcpay-bark:{store}:{row id}` and move to the provenance key once BTCPay
reports the payment. A Bark Lightning send or receipt (`payment_hash_source =
btcpay_bark`) links by its payment hash with one exact counterpart of the
owner's other Lightning wallets or a platform
([exchange Lightning payments](custody-resolution.md#exchange-lightning-payments))
only with the `_kassiber_bark_sync` stamp the sync writes on it, which file
imports strip; the first sync with a build that stamps reads the wallet's
whole history once when an earlier Lightning row lacks `_kassiber_bark_sync`
or an earlier on-chain principal row naming its 64-character transaction hash
lacks `_kassiber_provenance` (its outcome reports `provenance_reread: true`). On-chain rows link under the exchange rules (2026-12-05; see
[custody resolution](custody-resolution.md#exchange-withdrawals-that-name-their-txid)):
a send (`send-onchain`, `offboard`, `onchain-send`) whose `transactionHash`
names owned watch-only wallets' observed receipts whose owned outputs add up
to exactly its principal, in one wallet or split across several, and an
`onchain-receive` an owned wallet's observed send paid exactly, book as
`bark_txid_exact` transfers, Bark's or the miner's fee as the transfer fee; a
send to or receive from an exchange or a file-imported own wallet naming the
same txid for exactly the principal books as a
[recorded counterpart](custody-resolution.md#recorded-counterparts). Only
rows the Bark sync wrote count (it stamps on-chain rows with
`_kassiber_provenance`; a file claiming the Bark payload links nothing), never
a row the owner decided about: a kind, a taxability, an Austrian regime or
category, or an applied commercial document. Anything less exact holds for review, off-chain
`ark-receive` VTXO hashes stay unscoped, and Ark payments between two of the
owner's Bark stores are never linked: the sending row names no outpoint,
txid or payment hash, so there is no exact key.

Pending on-chain sends. The plugin lists an offboard (or another on-chain
send) before its transaction exists, without a `transactionHash`. Such a row
is not booked until a later sync reads it with the hash (2026-12-05): booked
earlier it could not link to the receipt and would read as a payment out.

Switching from a ledger. When the plugin of a store booked as a `BTC-ARK`
payment ledger starts serving wallet history, the next sync switches that
wallet to the Bark import if the store has no Lightning payment ledger.
Every active row the ledger booked must match
exactly one Bark row of the same direction and amount; it is kept with its id,
notes, tags and reviews, and takes Bark's fee, and an on-chain row takes the
provenance a synced one carries, so it links like one (2026-12-05). If any cannot be matched, the
sync stops with `bark_migration_conflict` (reason `unmatched_ledger_rows`,
listing each payment) and the book stays unchanged; excluding a payment that
was booked by mistake lets the switch go ahead. A row whose fee would change
while custody, a pair, a loan or source-of-funds evidence binds it refuses
too (`bound_by_review`).

Lightning through Bark. Lightning payments that settle into the Bark wallet
are the Bark import's. A `BTC-LN` payment ledger of the same store that already
booked one moves that row into the Bark wallet (`lightning_ledger_rows_moved`)
with its notes and reviews, and the ledger holds the payment back afterwards
(`held_tracked_elsewhere`); a ledger synced after the Bark wallet holds it back
from the start. Another wallet booking the same payment in the same direction
(for example a node connected to the book) stops the sync with
`bark_migration_conflict` (`booked_by_other_wallet`) until one copy is
excluded.

Network. No Bark field names the network; `btcpay inspect` shows a store's
`BTC-ARK` method with the network its own on-chain Bitcoin methods' addresses
prove when they name exactly one that a prefix fixes (`main` or `regtest`;
2026-12-05), and none otherwise. Setup takes the server's on-chain
network for the wallet, as for ledgers; `wallets create --kind custom
--payment-method-id BTC-ARK` needs `--network`. Every sync checks the Ark
addresses the store's Bark payments went to (`ark1…` mainnet, `tark1…` any
test network). A book bound to another network refuses the import with
`book_network_mismatch` before anything is booked. A server whose on-chain
network is only a `tb1` prefix (testnet3, testnet4 and signet look alike) sets
up no Bark wallet, wallet source or payment ledger at all: setup lists them as
unavailable (`network_ambiguous`) and refuses such routes with
`btcpay_network_ambiguous` ([book networks](book-networks.md#testnet3-and-testnet4)).

Bark's own exports and wallets outside BTCPay are not imported here (#353).
The plugin's behaviour above was checked against a regtest Ark server
(`./scripts/integration-harness.sh btcpay-bark`); its recorded answers are in
`tests/fixtures/btcpay_bark/`.
A `BTC-ARK` method cannot be mapped onto another tracked wallet.

Outside the Bark switches above, a store payment method that already imports
wallet history or books a payment ledger keeps doing so until that wallet is
archived. A store method mapped to a tracked wallet cannot also be imported or
booked as a ledger. This keeps one balance source per store wallet.

#### What is synced

Wallet syncs of a BTCPay wallet source or mapped wallet also refresh that
store's invoices, payment requests, and payouts, then create local link
suggestions (`btcpay provenance links --state suggested`). For confirmed
BTC receipts with a unique settled payment, sync shows the store, order
and invoice in place of the generic description. An explicit payment or
payment-method quote in the book's currency takes priority over automatic
market pricing. The receipt value is the amount paid times that rate.
See [BTCPay pricing](imports.md#btcpay-receipt-pricing). `btcpay provenance
sync --all` refreshes every configured store. Invoice origins recognise BTCPay
Point of Sale and Crowdfund apps, payment requests (titles are loaded when an
invoice has no description), plugin app routes, and WooCommerce/Shopify orders.
Unpaid invoices are not hydrated, unchanged pages are skipped, and open
(New/Processing) invoices are re-checked until they settle. Invoices priced in
bitcoin (`BTC`, `SATS`, common for Point of Sale and crowdfund apps) carry no
fiat price: reviewing them sets the commercial kind and leaves the
transaction's pricing to market rates.

Payouts cover invoice refunds (pull payments named `Refund {invoiceId}`),
pull-payment claims, and store payouts created by plugins such as Prism or
payroll tools. A completed payout's proof carries the txid or Lightning payment
hash; Kassiber suggests it only against an outbound transaction and reviews it
as `refund` or `expense`, never income. For a confirmed BTCPay wallet send
with a single completed payout matching the txid and the full amount sent
excluding fees, the generic description shows the store and payout ID.
Reviewing applies the payout's fiat
value as `btcpay_payout` pricing. Lightning preimages and encoded BOLT11/LNURL
destinations are not stored.

A send that pays several payouts at once is reviewed as one batch: confirming
any of its payouts confirms all of them, prices the transaction at their summed
fiat value (`payout_batch` granularity), and reopening any of them restores the
transaction. Payouts in different fiat currencies are refused as a batch.

#### Fees

BTCPay's wallet history reports each send as the net wallet change with the
miner fee folded in. When completed payouts explain a send, the difference is
booked as the fee (principal = the payouts, fee = the rest) on the next wallet
sync, including sends imported before their payouts completed. A remainder
above 0.002 BTC or at least half the send stays in the send, because it is
more likely an output Kassiber does not know about. Other sends keep BTCPay's
fee-inclusive amount, which is exact for balances.

#### Freshness

Kassiber does not receive BTCPay webhooks or any other push updates. Store data
is as current as the last sync, which is either explicit (`wallets sync`,
`btcpay provenance sync --all`, the desktop refresh) or background freshness
once the BTCPay source class is enabled. Every store refresh records its last
attempt, last success, and last error locally (`btcpay_store_sync_states`). `btcpay inspect` reports each configured store's `sync_state` and
a `stale_store_data` warning when a store was not refreshed for a day or its
last refresh failed; the transaction commercial panel shows the same age.

## Notes by backend type

### BTCPay

Use BTCPay when a store's invoices, payments, refunds, and payouts should
explain your wallet transactions, or when BTCPay is the only record of a store
wallet's history.

- prefer a read-only key plus a watch-only descriptor wallet for each store
  wallet; the wallet-history key trades safety for BTCPay's own labels
- one Kassiber wallet per real wallet: stores sharing a wallet map onto it once
- Lightning, LNURL, and plugin rails stay provenance; track the node or wallet
  that receives the funds as its own connection
- a Bark store (plugin 0.10 or later) imports its whole Bark wallet with the
  read-only key
- see [BTCPay Server](#btcpay-server-greenfield-api) for setup and limits

### Esplora

Use this for mempool-compatible HTTP APIs.

- good for address and descriptor refresh
- leaks queried scripts to the remote server
- easiest option when you are not running your own node
- an HTTPS endpoint with a self-signed certificate: trust it once with
  [`backends trust-certificate`](#self-signed-certificates)
- an HTTPS endpoint whose certificate chains to a root outside the public web
  PKI — a private or organizational CA, even one already installed in your system
  trust store — needs `CERTIFICATE` pointed at that root (or at the host bundle
  itself). The native Rustls-based observer ships its own root set and does not
  read the system store, so setting `CERTIFICATE` is also what moves this one
  backend onto the transport that enforces it

### Electrum

Use this for Electrum/Fulcrum-style servers.

- Kassiber uses scripthash calls and raw transaction fetches
- works for Bitcoin and for the current bundled Liquid endpoint
- accepts clearnet hosts and `.onion` hosts, for example
  `tcp://abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyzabcd.onion:50001`
  or `ssl://...onion:50002` when the server's TLS setup matches
- a server with a self-signed certificate (a home Fulcrum or electrs behind
  TLS): trust it once with [`backends trust-certificate`](#self-signed-certificates)
- `CERTIFICATE=/path/to/ca.pem` uses that verified CA bundle, or that pinned
  server certificate, as this backend's trust store
- `INSECURE=1` disables all certificate and hostname verification; it does not
  pin a self-signed certificate and should only be used against servers you control

### Tor / `.onion` backends

Supported backend URLs may be clearnet or `.onion`. For example:

```bash
kassiber backends create fulcrum-onion \
  --kind electrum \
  --url tcp://abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyzabcd.onion:50001 \
  --tor-proxy 127.0.0.1:9050

kassiber backends create esplora-onion \
  --kind esplora \
  --url http://abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyzabcd.onion/api \
  --tor-proxy 127.0.0.1:9050
```

In the desktop app, entering a `.onion` backend host prefills the standard
local Tor SOCKS proxy for that backend only. Keep your Tor service running
separately for these connections. The private Tor client below is reserved
for managed Core.

### Managed Bitcoin Core

In setup choose **Run Bitcoin Core locally**, or open **Settings →
Bitcoin → Set up or manage a local node**. Kassiber handles installation and
local RPC authentication without an admin password.
Setup downloads Bitcoin Core 32.1 for Linux x86-64,
Apple silicon or Windows x86-64. The app ships no Core binary. Other platforms
can connect to a separately installed node.

If you already use managed Core, stop the running node and open
**Settings → Bitcoin** to download and start the new version. Kassiber
reuses the selected data folder and watch-only wallets. Sign-in startup
waits until you install the new version.

**Connect through Tor** is on by default. **Install Tor and
Bitcoin Core** fetches the Tor Expert Bundle directly from
`archive.torproject.org` first. That server sees your IP. Kassiber checks
the pinned size and SHA-256 digest, starts a private Tor client, waits for
the connection, then downloads Core through Tor. Setup shows progress for
each step. Subsequent starts reuse the verified archive. The private Tor
client stops with Core. Kassiber never installs a system service.

Neither installer download has a total time limit. A network read that
receives no data for 30 seconds times out. This limit applies to the Tor
and Core archives only. Core's initial blockchain sync can take days.

At **5%** Tor is trying to reach its first relay. After 30 seconds at
that step, the private client retries once using the Tor Project's obfs4
bridges. A bridge is an alternative entry relay and sees your IP. Kassiber
checks the cached bundle again before using its Lyrebird helper and bridge
list. No extra download is needed. The progress display restarts for the
bridge attempt. This also applies to background and sign-in starts.

To skip the direct Tor download, choose **Use my own Tor** with your trusted
local Tor service running on `127.0.0.1:9050`. The SOCKS5 greeting on Start
checks protocol support and cannot authenticate the service. In both Tor
modes the installer sends the Core download hostname to Tor. Core restricts automatic
connections to onion peers, disables DNS seeding and local DNS lookups, and
routes outbound connections through the same proxy. Initial sync can be
slower. A proxy failure never enables direct networking. If the private Tor
client cannot connect within three minutes, Core stays stopped. Retry or
choose **Use my own Tor** if you have a working local Tor service.

Uncheck the box to permit direct download and Bitcoin networking for that
start only. This exposes your IP to the servers and peers you contact.
Stop and start again to change routes. Wallet RPC always stays on loopback.
This option governs managed Core only. It leaves other backends, application
update checks and provider settings unchanged.

The installer checks the exact archive length and SHA-256 digest before
extracting just `bitcoind`. It checks the executable digest before publication
and on every launch. The trusted hashes come from the Kassiber build. There is
no runtime signing-key lookup, OpenPGP check or automatic Core upgrade. For a
release update, compare the official SHA256SUMS with independent Guix builder
results, update both digests and sizes in `crates/node/src/install.rs`, and
run the ignored `verify_release_archives` test against all three archives.
For Tor Expert Bundle 16.0.4, the pins in `crates/node/src/tor.rs` were
checked against the detached archive signatures and signed checksums from
Tor Browser Developers (primary key
`EF6E286DDA85EA2A4BA7DE684E2C6E8793298290`). Verify both at each update
and run `verify_bundles_and_run_offline` with `KASSIBER_TOR_ARCHIVES`
pointing to the directory containing all three bundles.

Choose storage before the first start. The choice sticks for this data directory.

**Change folder…** selects an existing folder on a trusted local disk, including
an external SSD. Kassiber shows free space for that disk where available.
On the first verified start it creates a new **Kassiber Bitcoin Core**
subfolder for blocks, chainstate, indexes and watch-only wallets. Use an
encrypted drive that supports private directories and file locking.

If the selected folder already holds a mainnet node (its `blocks` and
`chainstate` folders), Kassiber uses that data where it is instead of
downloading the chain again. It never costs you blocks: Kassiber does not
interpret how you prune, and its Core deletes no block in this folder by itself.

- If the oldest block file is still there, the node runs as an archive.
- Otherwise it runs with `-prune=1`, Core's manual mode, and nothing asks it to
  prune. The folder therefore grows with the chain until your own Core prunes it
  again.
- The block filter index is built for an archive. Core cannot build it once
  blocks are gone, so it stays off for a pruned node. Wallet scans still work,
  more slowly. Your own indexes catch up when your Core runs again.
- Kassiber's Core ignores your `bitcoin.conf`. A node that keeps its blocks
  elsewhere (`blocksdir`) is refused: start it yourself and
  [connect to it](#bitcoin-core-rpc).

Quit the other Bitcoin Core before you start. Two programs cannot share a data
folder, and Kassiber refuses one that is in use without changing it. It adds
three things to the folder: a marker file, `kassiber-settings.json` and
`kassiber-wallets` with its watch-only wallets. Core uses that as its wallet
folder, so it does not load the wallets already there, not even an unnamed one,
which it would otherwise open by itself. If the data turns
out to follow the [other side of the 2026 split](#the-2026-chain-split), Core
is stopped. After Kassiber's Core 32.1 has used the folder, a much older Core
may not open it. If Core cannot open the folder or refuses its chain on the
first start, you can choose another one. After that the folder is fixed, and
existing data is no longer offered.

The executable, Tor files, RPC cookie and folder selection stay on the
computer. The book stays in its original location.

Before ejecting, press **Stop** and wait for **Stopped**, then eject through
the operating system. Pulling a running drive risks corruption. With the
drive disconnected you can use saved history and reports. The managed node
and its wallet syncs require the original data folder and its hidden marker.
Reconnect at the same path or drive letter, select **Check drive**, then
**Start Bitcoin Core**. A missing folder never triggers another blockchain
download, a switch to the internal drive or a public server.

- **Archive** is the default. Budget at least 1 TB and room for growth. Choose
  this for older wallets, many wallets, or importing more history later.
- **Pruning** still downloads and checks the full blockchain. The 10 GiB
  target covers block files only. Allow at least 50 GB for the node and room
  for growth. A wallet birthday before retained history can require downloading
  the chain again. Do not move the birthday forward to bypass a coverage error.

Kassiber shows available space when the filesystem reports it. If the
drive has less than 1 TB free, setup preselects **Space-saving** until the
user picks a mode; neither choice starts Core. Starting with too little space
requires explicit risk confirmation. If the estimate is unavailable,
check free space on the selected drive before starting. Initial
validation can take days. Core uses a basic block filter index for rescans
and its default `assumevalid` setting. It downloads the full chain and may
skip historical script checks for sufficiently buried blocks on the chain
containing its built-in block hash. No snapshot or public wallet server is used.
The first sync can stay below 1% while Core finds peers and checks block
headers. This is separate from the Tor connection percentage.
Once the start request is accepted, continue onboarding during Tor setup, download,
verification or initial block validation. Setup saves the local reference
without contacting the node. If the download fails, the book can still be
created. Select the node in **Connections** to retry from **Settings → Bitcoin**.
A failed status read keeps the stop control available for a running session.
For a foreground session, stop Core before changing connections during setup.
**Other connections** leaves a background session running. In an existing book
choose **Add to this book** to save the endpoint. Existing
wallet assignments stay in place. Additional books in the same folder can
reuse the managed backend when its endpoint, network and local cookie match.
The folder keeps its default server. Select the local backend for wallets you
want to move. A managed wallet sync waits for mainnet with initial download
finished and a positive block count matching the known header count. Retry
the wallet sync after validation. Node progress alone establishes no wallet
history, ownership, or report readiness.

One Core process shares the chain and block filters across wallets. Each
wallet keeps its own watch-only Core wallet and scan checkpoint. First scans
still cost time per wallet. For frequent imports across large wallet sets,
connect your own full-history Electrum or Fulcrum indexer through the first
option. Kassiber does not install an indexer.

**Stop** and offline mode end a managed session. By default quitting Kassiber
also stops Core. Opening Kassiber or a book never starts it. Two independent
options are off by default.

- **Keep Core running after I quit Kassiber** applies to this start. Downloads,
  validation, peer connections and local RPC can continue in a separate
  process while the desktop is closed. Reopen **Settings → Bitcoin** to see
  progress or stop Core. To change this choice, stop and start again.
- **Start Bitcoin Core at sign-in** adds a per-user login item on Linux desktops
  supporting XDG Autostart, macOS and Windows. On Windows, look for **Kassiber
  Bitcoin Core** under **Settings → Apps → Startup**. This needs no administrator
  privileges. Windows can disable it independently. The option is unavailable
  if the executable path cannot fit in a Windows startup command.
  It starts the installed node with Kassiber’s private Tor client even when
  Kassiber is closed. It skips startup if either package is missing, the data
  drive is absent or offline mode is active. It never downloads software or
  reuses a direct-network exception. If skipped, start manually when ready.
  Uncheck the option to disable future starts. Use **Stop** separately to
  end a running session.

The same node is available in a terminal. A command ends before the node does,
so the node always runs in the background:

```bash
kassiber node status
kassiber node start --archive --download            # first start
kassiber node start --folder /Volumes/SSD/Bitcoin --download   # existing node data
kassiber node start                                 # later starts
kassiber node stop                                  # waits for a clean shutdown
kassiber node sign-in on
```

The first start needs `--archive` or `--pruned`, unless the folder already holds
a node. Nothing is downloaded without `--download`. `--tor` is `private`
(default), `own` or `off` for that start only. A new node on a drive with too
little space needs `--allow-low-space`. `start` returns at once; `status` shows
the progress and any refusal such as `in_use`. A node that the open app runs
without **Keep Core running** shows `in_app: true` and is controlled there.
Sign-in belongs to the program that turned it on, the app or the command;
`autostart_elsewhere: true` means the other one did. `sign-in off` works from
both. The
commands are refused offline like the app's, never go through the operator
broker, and are not offered to the assistant or MCP. Save the node as a book's
backend in the app, or with `kassiber backends create` using the URL and cookie
below.

The helper never opens a book or starts wallet syncs. By default the data lives under
`bitcoin-core/main` in the OS user's native Kassiber state directory.
The default and custom folders are both outside the book, its SQLCipher
encryption and its backups. Protect the data directory
like any other watch-only wallet. Removing a book or backend leaves it intact.
Core uses its own settings file for reopening watch-only wallets and ignores
the user's bitcoin.conf. RPC is restricted to `http://127.0.0.1:38329` with
a local cookie. Keep this port free. If the daemon crashes, check for a
surviving process before restarting. No other Core process is stopped.

#### Optional transaction index

In **Settings → Bitcoin**, Kassiber can offer **Enable**
for a synced, dedicated foreground archive. It requires a verified
absence of the index and at least 100 GB free. This is a conservative
admission threshold, not a size estimate. The action restarts only the
managed child with its existing network options and one extra option,
`-txindex=1`. The previous launch options remain available for rollback.
Kassiber saves the setting privately only after Core reports the index,
which may still be building. If verification fails it attempts to restore
the previous launch. It never edits an external configuration, changes
pruning or starts a chain download to enable the index.

### Bitcoin Core RPC

Use this when you run your own node.

Kassiber checks the chain before any wallet sync, including incremental
refreshes. It rechecks the network, sync state and pruning coverage before
each watch-only import attempt. Core must report that initial block download has finished and
validated height matches known headers. If readiness is unknown or Core
is catching up, retry the wallet sync later. A ready chain says nothing
about how far an individual wallet scan has progressed. A pruned node
must still retain the history the wallet needs.

Wallet RPC is required for watch-only scans. Basic block filters can speed
up rescans. An unavailable filter read alone does not establish that filters
are disabled. `txindex` and `txospenderindex` support historical lookups
and graph analysis and are optional for ordinary wallet scans.

- supports Bitcoin descriptor/xpub/address refresh from your own node
- Kassiber creates or reuses a dedicated watch-only Core wallet per Kassiber wallet
- Read-only RPC calls can reuse connections. Wallet creation and imports
  release their connections after each request to leave room for other wallets
  under Core's RPC connection limit.
- descriptor imports are ranged per receive/change branch; repeated refreshes
  widen the range from observed transaction history / UTXOs and otherwise use
  `listsinceblock`
- Core extends an imported range on its own once an address in it is used
  (Core 31: up to 1000 beyond the last used index) and refuses a later import
  over a smaller range. Kassiber then imports that descriptor again over the
  range Core reports and keeps scanning its own range; any other import
  failure still stops the sync
- Core's wallet RPCs describe only the inputs the wallet itself spent, and
  custody pairs a receipt with another wallet's send only when every input
  of the receipt is valued. So the sync asks Core for a receipt's inputs
  from the block's undo data (`getrawtransaction txid 2 blockhash`, no
  transaction index needed) when another wallet's send in the book may pair
  with it:
  - the send names the receipt's txid: a BTCPay Bark on-chain send's
    `transaction_hash`, an exchange withdrawal's txid (`txid`, Coinbase's
    `network.hash`, a typed external id), another wallet's own send
    ([exact txid links](custody-resolution.md#exchange-withdrawals-that-name-their-txid));
  - a platform withdrawal names no txid, and the receipt is at most its
    amount and falls between one day before and four days after it, a
    superset of the [amount and time](custody-resolution.md#exchange-movements-without-a-txid)
    window.

  Books without such sends make no extra request. The Core wallet has to
  sync after the send is in the book: a confirmed receipt it stored earlier
  is refreshed once by replaying the wallet's history, and an unconfirmed
  one when a block confirms it. When Core cannot supply the inputs (a pruned
  block), the receipt stays as it was and is not asked for again; review
  that pair by hand
- Cookie paths starting with `~/` use the current user's home directory.
  Windows uses the Windows user profile and also accepts `~\`.
- local desktop detection understands default cookie files plus `bitcoin.conf`
  RPC auth/ports, and the health probe reports peers, sync state, wallet RPC
  support, pruning, IBD, and BIP158 filter-index availability
- this keeps refresh state isolated instead of mixing unrelated watch-only imports together
- plain `http://` is only safe on localhost or over a trusted tunnel
- HTTPS verifies against `SSL_CERT_FILE` when that is set, else on Linux the
  first readable host CA bundle file (for example
  `/etc/ssl/certs/ca-certificates.crt`), else Kassiber's bundled Mozilla roots.
  macOS and Windows therefore use the bundled roots: the macOS keychain and
  the Windows certificate store are never read, so a CA you installed there is
  not trusted. `CERTIFICATE` selects a custom CA bundle or a pinned server
  certificate (see [self-signed certificates](#self-signed-certificates)),
  while `INSECURE=1` disables verification for that backend only

## Asking a backend

`ui.backends.query` asks one Bitcoin backend (the named one, else the book's
default) one fixed question about the Bitcoin network. The assistant offers
it as `ui_backends_query`, MCP agents as `backends_query` from the
`operator` grant, and the CLI as `kassiber backends query QUESTION
[--backend NAME] [--height N | --hash HASH] [--txid TXID]`. It is not a passthrough: each question maps to the reads
below, and each answer is rebuilt field by field. A question the backend kind
cannot answer comes back as `supported: false` with a reason, and nothing is
contacted. Kassiber never falls back to another backend.

| Question | Bitcoin Core RPC | Esplora / mempool | Electrum |
| --- | --- | --- | --- |
| `tip` | `getblockchaininfo`, `getblockheader` | `blocks/tip/hash`, `block/<hash>` | `blockchain.headers.subscribe` |
| `sync_status` | `getblockchaininfo` | unsupported | unsupported |
| `fees` (1, 3, 6, 12, 24, 144 blocks) | `estimatesmartfee` per target, `getmempoolinfo` | `fee-estimates` | `blockchain.estimatefee` per target |
| `mempool` | `getmempoolinfo` | `mempool` | `mempool.get_fee_histogram` |
| `block` (`height` or `hash`) | `getblockhash`, `getblockheader`, `getblock` (verbosity 1, optional) | `block-height/<h>`, `block/<hash>`, `block/<hash>/status`, tip height | by height only: tip, `blockchain.block.header` |
| `tx_status` (`txid`) | `getrawtransaction`, then `getblockheader` or `getmempoolentry` | `tx/<txid>`, tip height | `blockchain.transaction.get`, the history of up to three of its output scripts, tip and block header |
| `fee_bump` (`txid`) | `tx_status`'s reads, then `fees`' reads when it is unconfirmed | as for `tx_status`, then `fees` | as for `tx_status`, then `fees` |
| `mining` | `getmininginfo` | unsupported | unsupported |
| `node_info` | `getnetworkinfo` | unsupported | `server.features` |

Every answer carries the question, the backend's name, kind and network
(never its URL or credentials), and a note that network data is not
accounting evidence. Kassiber never treats it as ownership, cost basis or a
tax fact. Dropped on purpose: `getnetworkinfo`'s `localaddresses` (the
node's own public addresses) and each network's `proxy`, Electrum's `hosts`
and donation address, and block transaction lists. Core finds a confirmed
transaction that is not in the mempool only with `txindex`; without it,
`tx_status` says `found: false` with that hint. Electrum looks a transaction's
height up through its output scripts, so `confirmed` is unknown when none of
the searched scripts lists it. `tx_status` also says whether the transaction
signals replaceability (`signals_rbf`: an input sequence below 0xfffffffe).

`fee_bump` is advice for a stuck transaction. For an unconfirmed transaction
whose fee and size the backend reports (Core from the mempool, Esplora
always, Electrum only for mempool entries its history lists), it gives the
fee rate, whether it is below the node's mempool minimum (Core only), and for
each fee target (floored at the node's mempool minimum when reported): whether the rate already suffices, what a replacement would
pay (`rbf_fee_sat`: the effective rate times its size, at least the old fee plus
1 sat/vB, and `rbf_extra_sat`), and what a child spending one of its outputs
would pay (`cpfp_child_fee_sat`, assuming a 110 vB child, at least the mempool
minimum for that child). A confirmed or
unknown transaction, or one without a known fee, gets a `reason` instead.
Kassiber is watch-only: it builds, signs and broadcasts nothing, so the user
bumps the transaction in their own wallet.

In the desktop, a saved Bitcoin Core, Esplora or Electrum backend's settings
page has an **Ask this backend** card: buttons for the latest block, fee
estimates and the mempool. Each press sends one `ui.backends.query`.
For Core, **Test connection** includes a one-time sync status. Connecting
your node, selecting it in **Connections** or making it the default also
enables automatic status updates for that connection while **Connections**
or **Settings → Bitcoin** is open. This does not start a wallet scan.
The optional index action for a managed archive shows the free space
requirement and restart before a single click authorizes both the change
and restart. For an external server, Kassiber can explain how to enable
missing block filters, but leaves configuration and restarts to its operator.

Asking is an explicit action. The assistant always asks before calling it
(only **Full access** skips the card), offline mode and `KASSIBER_NO_EGRESS`
refuse it before any connection, and each socket read or write waits at most
10 seconds within a 30-second request budget (hostname lookup has no deadline). Asking about a
txid tells that server you are interested in it; ask your own node when that
matters. See [privacy and security](privacy-and-security.md#external-requests-complete-list).

## Self-signed certificates

A node you run yourself often serves TLS with a self-signed certificate.
Kassiber does not trust it silently: you see its SHA-256 fingerprint once,
compare it with the server, and confirm. The certificate is then pinned for
that backend only. This works for Electrum `ssl://`, Esplora / Explorer API
`https://`, and Bitcoin Core RPC `https://` backends, and for market prices
read from your own mempool. The backend can be saved already or
being added in the desktop (see [adding a backend](#trusting-a-new-backends-certificate)).

```bash
kassiber backends trust-certificate home
# fails with confirmation_required and prints, for example:
#   node.local:50002 presents a certificate with SHA-256 fingerprint 81:4C:...:6A
kassiber backends trust-certificate home --fingerprint 81:4C:...:6A
```

Compare the fingerprint with the one the server itself reports, for example
`openssl x509 -noout -fingerprint -sha256 -in <the server's certificate file>`
on the node. Colons and case do not matter in `--fingerprint`.

What happens:

- Fetching is an explicit action only: the command above, or **Fetch
  certificate** in the desktop dialog. Kassiber connects through the
  backend's configured proxy, completes the TLS handshake far enough to check
  the server's signature with the certificate, and stops: no request, no
  backend credentials, and no application data are sent to the backend (a
  configured proxy is negotiated as usual, with its own credentials). Launch, status, listing
  backends, opening Settings, connection tests, and syncs never fetch a
  certificate. Offline mode refuses it.
- Confirming fetches again and pins the certificate only if the server still
  presents the fingerprint you confirmed (`backend_certificate_mismatch`
  otherwise, and nothing is written). The pin is the server's certificate as
  one immutable PEM file named by its SHA-256,
  `<data root>/certificates/<sha256>.pem`, owner-only (`0600` in a `0700`
  directory owned by you; an existing directory is tightened, one owned by
  someone else is refused). The backend's `CERTIFICATE` is then switched to
  that file and `INSECURE` turned off in one write transaction, and only if
  the backend still has the URL, kind, proxy, certificate and insecure
  setting the certificate was fetched for
  (`backend_certificate_config_changed` otherwise). Before committing,
  Kassiber checks that the backend as it now resolves would connect with
  exactly this pin and with verification on (`backend_certificate_not_effective`
  otherwise). A refusal leaves the previous pin and setting in place; a
  replaced pin file no backend refers to is removed after the commit. Only
  files with that `<sha256>.pem` shape are ever removed: a CA bundle of your
  own in the same folder stays.
- The desktop binds its confirmation to what you reviewed: a fetch returns a
  `revision` of the backend's kind, URL, proxy, certificate and insecure
  setting, and trusting with a revision the backend no longer has is refused
  before any connection (`backend_certificate_config_changed`).
- A backend whose kind, URL, proxy, certificate or insecure setting is
  overridden by an environment variable (`KASSIBER_BACKEND_<NAME>_<FIELD>`)
  is refused before any connection (`backend_certificate_overridden`, naming
  the variables but not their values): a stored pin could be silently unused.
- There is nothing to pin, and the command says so
  (`backend_certificate_already_trusted`), when the certificate already chains
  to a trusted authority or already matches the backend's `CERTIFICATE`.
- A pinned certificate has to be a well-formed TLS server certificate that is
  in date (`backend_certificate_unpinnable` otherwise). Its host names are not
  checked: the pin is that exact certificate, and only the server holding its
  key can present it, so a self-signed `localhost` certificate keeps working
  when the node is reached as `192.168.1.10` or `node.local`. This applies to
  any `CERTIFICATE` file holding the server's own certificate; a CA
  certificate still verifies the server's chain and host name as usual.
- A pin this flow wrote is an exact-leaf pin. Kassiber recognizes it by its
  shape, a `certificates/<sha256>.pem` file holding exactly the one
  certificate whose SHA-256 is its name, and accepts only that certificate,
  checking its validity dates on every connection. Even a confirmed
  certificate that is also a CA (some self-signed certificates are) never
  vouches for another leaf it signed: that is `tls_certificate_changed`. A
  `CERTIFICATE` file of your own, anywhere else or with any other content,
  keeps the rule above: its certificates also act as CA roots for the
  server's chain.
- Plaintext URLs (`tcp://`, `http://`), BTCPay, and Lightning backends are
  refused (`backend_certificate_plaintext`, `backend_certificate_unsupported`).
  A `.onion` backend needs its Tor proxy as for any connection.

Sync and connection errors name the problem so the desktop can offer this
flow: `tls_certificate_untrusted` when no certificate is configured and the
server's chain reaches no trusted authority, and `tls_certificate_changed`
when the backend has a `CERTIFICATE` and the server presents another
certificate. A changed certificate is never accepted or re-pinned on its own.
If you replaced the server's certificate yourself, run the trust flow again;
the dialog and the command show which pinned fingerprint it replaces. If you
did not, treat the server as impersonated.

In the desktop app, an edited backend in **Settings** has a **Server
certificate** row with **Check certificate…**, highlighted when a connection
test failed for one of these reasons. A wallet sync that fails for one of them
offers the same dialog beside the error on the wallet's page. Neither is an
AI or MCP tool: trusting a certificate is your decision.

### Trusting a new backend's certificate

**Settings → Network → Add backend** offers the same dialog before the
backend is saved, so a server with a self-signed certificate can be added
without turning verification off. It appears only after the form's
connection test (**Test connection**, or **Connect and save**) failed because
the certificate is not trusted (or changed from the one the form already
pins), and only for an Electrum `ssl://` endpoint or a custom `https://`
Explorer API / Core RPC endpoint with verification on.

- **Check certificate…** opens the dialog and contacts nothing. **Fetch
  certificate** reads the certificate of the form's endpoint through the
  form's proxy, exactly as for a saved backend: the form's kind, URL and proxy
  are all that is sent to the daemon, never credentials.
- **Trust this server** sends the fingerprint you reviewed and the form's
  endpoint as it is then. The daemon refuses an endpoint or proxy that
  changed since the fetch (`backend_certificate_config_changed`, before
  connecting), fetches again, refuses a different fingerprint
  (`backend_certificate_mismatch`), and writes the same owner-only
  `<data root>/certificates/<sha256>.pem` pin. No backend is saved or changed.
- The form then uses the pin as the backend's certificate, runs its
  connection test again with it, and shows the trusted fingerprint. **Add
  backend** saves the backend with that certificate. The pin is bound to the
  kind, URL and proxy it was confirmed for: changing the server, host, port or
  proxy drops it from the form (and the fingerprint line) before anything is
  tested or saved, so the certificate has to be checked again for the new
  endpoint. Closing the form, or switching books, while a fetch or trust is
  running discards its answer.
- While **Use a proxy** is on but its host or port is blank, the form says so
  and blocks **Test connection**, saving and the certificate check: an
  incomplete proxy never turns into a direct connection.
- A pin trusted from the form but never saved stays in the certificates
  folder (as does the pin of a deleted backend); trusting the same
  certificate again reuses the file.
- Expired or not-yet-valid certificates are refused
  (`backend_certificate_unpinnable`, with `reason` and the certificate's
  `not_before`/`not_after` in the details) and the dialog names the date.
  A pinned certificate that later expires is refused too: every connection
  with certificate verification on checks the pin's validity dates. Such a
  connection to a server whose certificate has expired fails with
  `tls_certificate_expired` ("The server's TLS certificate has expired")
  rather than a generic network error, and the form says so instead of
  offering trust. A backend with `INSECURE=1` (**Disable TLS certificate
  verification**) checks no certificate at all, dates included.

The pin lives in the data root, so a backup restored elsewhere, or a data root
moved to another path, needs the certificate trusted again
(`backend_tls_config_invalid` until then).

## Descriptor and Liquid notes

Descriptor wallets derive receive and change scripts locally and then refresh
through an Esplora- or Electrum-backed backend. They accept output descriptors,
common descriptor exports, and plaintext BSMS descriptor records. Source refresh
also updates the durable local UTXO inventory shown in the desktop wallet
detail view.
The default gap limit is 100 unused addresses per branch, and Kassiber caps the
configured gap limit at 5,000 to avoid accidental runaway scans. If a
backend-synced wallet's active transaction history ever produces a negative
running balance, Kassiber runs one full repair refresh; descriptor/xpub wallets
use a temporary widened gap limit for that repair so missed high-index receive
or change addresses can be discovered without permanently changing the stored
wallet config.

Example Bitcoin descriptor wallet:

```bash
bash -c 'kassiber wallets create \
  --label vault \
  --kind descriptor \
  --backend mempool \
  --descriptor-fd 3 \
  --change-descriptor-fd 4 \
  --gap-limit 100' \
  3< <(printf '%s\n' 'wpkh([fingerprint/84h/0h/0h]xpub.../0/*)') \
  4< <(printf '%s\n' 'wpkh([fingerprint/84h/0h/0h]xpub.../1/*)')

kassiber wallets derive --wallet vault --count 5
kassiber wallets sync --wallet vault
```

Example Liquid descriptor wallet:

```bash
bash -c 'kassiber wallets create \
  --label event-liquid \
  --kind descriptor \
  --backend liquid \
  --chain liquid \
  --network liquidv1 \
  --descriptor-fd 3 \
  --change-descriptor-fd 4 \
  --gap-limit 100' \
  3< <(printf '%s\n' 'ct(slip77(...),elwpkh(.../0/*))') \
  4< <(printf '%s\n' 'ct(slip77(...),elwpkh(.../1/*))')
```

Liquid UTXO inventory is only populated when Kassiber can unblind the output
locally from descriptor material. If private blinding keys are missing, the
desktop UTXOs table shows a Liquid unblind blocker instead of guessing output
amounts or assets.

For Liquid:

- private SLIP77 blinding keys are required for full sync and fee accounting
- Kassiber accepts modern `ct(...)` and `elwpkh(...)` syntax and normalizes it internally
- the bundled `liquid` backend is still a third-party server from your machine's perspective

## Security reminders

- public backends learn your queried scripts and timing
- descriptor sync leaks more wallet structure than fixed-address sync
- descriptors and blinding keys are Kassiber-managed secrets; prefer stdin/fd
  entry over inline argv, and avoid temporary plaintext descriptor files
- `tor_proxy` is a deliberate per-backend routing choice. It is honored by
  Electrum, Esplora / Explorer-API HTTP reads, BTCPay Greenfield sync, Bitcoin
  Core RPC, and mempool-rate fetches that use a configured backend. Partial
  routing is supported: a proxy on one backend does not route any other
  backend, AI provider, or standalone rate provider. Values may be `HOST:PORT`,
  `socks5h://HOST:PORT`, `socks5h://USER:PASS@HOST:PORT`, or `http(s)://...`;
  percent-encode special username/password characters. It is not a bundled Tor
  daemon or a global proxy for standalone Coinbase/CoinGecko rate providers.
  The desktop setup forms detect `.onion` hosts, prefill `127.0.0.1:9050`, and
  keep the notice scoped to the backend being edited; Tor itself must already be
  running.
- credentials in argv (`--token <value>`, `--password <value>`,
  `--auth-header <value>`, `--username <value>`) land in shell history
  and the process listing — use the `--*-stdin` / `--*-fd FD` variants
  instead; argv forms warn but still work for legacy scripts
- after `kassiber secrets init`, secrets do not belong in the plaintext
  `backends.env` bootstrap; lift any pre-existing entries into the
  encrypted `backends` table with `kassiber secrets migrate-credentials`
  (URLs and other addressing fields stay in the dotenv)
- `backends get` / `list` are safe-to-record only for secret-bearing config values; other metadata may still be sensitive

See [Privacy & security](privacy-and-security.md) for the current privacy model and outbound request inventory.
