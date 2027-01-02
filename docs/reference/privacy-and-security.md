# Privacy & security

Kassiber is local-first. The database and all computation stay on your
machine. There is no telemetry, crash reporter, license check, or analytics.
Shipping, displaying, or preconfiguring a backend is not network consent.
Kassiber does not probe configured backends on launch or on a timer; a sync,
connection test, refresh, or narrowly enabled background feature must be
explicitly requested by the user.

Kassiber checks GitHub for releases on request or with the app-wide
permission for automatic checks. Downloading a desktop package and
opening it each require a separate click. Outbound traffic is limited to
the requests listed below.

Kassiber is pre-release (`0.1.x`) — treat this as a description of
current behavior, not a long-term contract.

## Kassiber Proof

An ordinary export makes no proof. On request, a [Kassiber Proof](kassiber-proof.md)
of a tax report discloses the country's rules, the method and, for each tax
year, proceeds, cost basis, gain and what paid network fees realized. A proof
of a source of funds discloses the deposit, its amount, how many transactions
lead to it, how many of them the path begins with, how many links are the
holder's own statement, how many inputs nothing explains, and the oldest year.
If the user has the path's wallets sign, it discloses the day named in the
signed message and a day before which all coins were in those wallets, in place
of that year.
Neither holds another transaction ID, address, public key, signature or amount. Both show
the rough size of the calculation, as a power of two. The report around a proof
shows what it always shows. Treat the original QR image like the report: it
carries the proof.

Making and checking a proof stays on the computer. The program
`kassiber-proof` receives the private data over a pipe, never in a file, an
argument or an error text, and has no network code. It ends when Kassiber
ends, when the app is locked and when the book is closed; an unfinished export
leaves no file. A source of funds needs transactions and block headers the
book does not hold; see the table under
[external requests](#external-requests-complete-list). On Linux,
`scripts/check-packaged-cli-no-egress.sh` blocks sockets and watches DNS calls
while a package makes and checks a proof of a tax report.

## Check codes on exports

Each report export saves a [check code](report-design.md#check-codes) beside
the file. Report PDFs also carry a comparison page, including PDFs within
source-of-funds bundles. A one-page transaction confirmation has only the
separate PNG. Keeping the PNG private does not remove a code inside the
PDF. Use `--no-verify-qr` at export to omit both. Creation and desktop
PDF and QR comparison are offline and never contact a verifier. The desktop
decodes the selected PNG in memory and reads only the file or folder the
recipient selects next. It never follows the decoded URL. For an export with
a proof the app sends the proof and the selected bytes over a local pipe to
the bundled CLI with network access disabled. The worker starts before
book initialization, receives no paths and returns only the result. It uses a
2 MiB proof limit, a 20 MiB report limit and a 60 second deadline. The result
is cleared when leaving Reports, switching books or locking the app. No
amounts go to notification history.
The preview draws static artwork. The links to the verification guide and
the GitHub repository are ordinary PDF links. Rendering the report makes
no network requests.
Opening a QR link visits the static site at `https://kassiber.app/verify/`.
The host can see the visit. The fragment after `#` stays out of the HTTP
request. The page reads it locally and attempts to remove it from the
address bar. QR readers, browser history, extensions and site scripts
can access the link. Treat it as sensitive. The file check reveals a
randomized checksum and its labels: tax country, report type, Kassiber
version and commit. Anyone with the code can test candidate files.

The Astro verifier in kassiber-marketing compares selected files in the tab.
Camera access begins only on an explicit scan. No report, camera frame,
proof or result is uploaded. A website operator controls the delivered
code. For sensitive material use an independently reviewed offline copy
and a bare QR generated with `--offline`.

## The big gotcha: not running your own node

Compatibility wallet sync reads Esplora's `blocks/tip/hash` or Electrum's
`blockchain.headers.subscribe` to bind local history caches to block identity.
During that same sync, Esplora tip-height and block-at-height reads or Electrum
header-at-height reads prove that a taller tip extends the previously observed
chain before reusing unchanged histories.
These reads use the selected backend's existing authenticated transport and
proxy policy during that sync; configuration, launch and display do not trigger
them.

Desktop setup requires an explicit selection under **Public servers**.
Choosing **Bitcoin Austria** enables two Bitcoin mainchain backends:

- `mempool` → `esplora` → `https://mempool.bitcoin-austria.at/api` — a
  Bitcoin Austria Explorer API.
- `fulcrum` → `electrum` → `ssl://index.bitcoin-austria.at:50002` —
  Bitcoin-Austria-operated Electrum/Fulcrum indexer.

The **Server** menu can replace that pair with one public
server from the Settings presets: `electrum.blockstream.info:50002`,
`electrum.emzy.de:50002`, or the `mempool.space` or `blockstream.info`
Explorer API. Only the chosen server is then added for Bitcoin, and it sees
the addresses you sync, as the pair's operator would. Emzy's certificate is
self-signed; Kassiber ships it and accepts that exact certificate, or a
publicly trusted one should the operator switch (see
[built-in defaults](backends.md#built-in-defaults)).

First-run desktop setup configures Bitcoin only. For a new public setup
it passes `include_liquid_backends: false` to `ui.onboarding.complete`.
The two unused Liquid presets are recorded as removed to keep them out
of connection checks after a restart.

- `liquid` → `electrum` → `ssl://les.bullbitcoin.com:995` — a
  third-party Liquid Electrum endpoint operated by BullBitcoin.
- `liquid-blockstream` → `electrum` → `ssl://blockstream.info:995` —
  a third-party Liquid Electrum endpoint operated by Blockstream.

Liquid servers defined in `backends.env` or the process environment and
servers used by a wallet are preserved. A stored default that named an
omitted preset falls back to `fulcrum`.

**Check connections** probes every configured backend. When adding a Liquid
wallet without a compatible server, **Choose server** opens Settings → Liquid.
Opening the editor neither saves nor contacts a server. **Test connection**
and **Connect & save** contact the selected endpoint. Adding a server does
not sync a wallet. CLI `kassiber init` on a fresh data root still seeds all
four presets.

Connections recommends an existing node and waits for a choice.
After the user chooses an operator, the form shows the Bitcoin hosts from
the local presets before the user continues. Review names the choice and
who can see the lookups. Setup itself does not contact them.

**My own node or server**, **Run Bitcoin Core locally** and
**Stay offline** do not enable these presets or
public explorer links. Offline books can still use manual imports and reports.
Settings → Privacy → **Open explorer links on public websites** turns the
public explorer fallback off for any setup (on by default where the setup
allows it): links then open only on an explorer the user added, and without
one no explorer link is shown. The choice is a renderer preference, kept apart
from the setup-derived fallback so a backend refresh cannot re-enable it.

The desktop's local service generates report PDFs with Typst. Templates
can access only bundled resources and data supplied in memory. Rendering
runs with the service's permissions, without a separate OS sandbox or
container. **PDF preview** uses this same layout step. The service supplies
freshly drawn pages to the desktop, which displays them as inert images.
The live preview accepts only report selections. It cannot open PDF bytes, file
paths, URLs or attached invoices. The page images stay in memory and leave
the view when the book changes, the app locks or masking is enabled.

The live preview in Reports uses the same local renderer. Portfolio and
wealth previews and exports use only the confirmed wallet IDs. Changing
that selection clears permission to show names and IDs for a single PDF.
The separate **This visit** permission lasts until revoked or you leave
Reports. Austrian filing PDFs cover the whole book.

Live Excel and CSV previews in Reports use the same book and disclosure
choices as the export form. The desktop decodes the service's in-memory
tables locally. Switching formats discards any permission specific to a
single PDF. Previewing a table neither saves it nor attaches it to chat.
The same applies to a file opened for inspection from Imports. **Ask about
selection** stages the displayed workbook or individual CSV in the draft.
The range points to the cells of interest and does not limit the file
to those cells. Sending uses the normal attachment permissions.

The optional JSONL chat export writes the current conversation and its
available tool details to the file you choose. This can include financial
data, code, calculation results, decisions and review previews. Inspect
it before sharing. There is no automatic export.

For a transaction receipt the service also returns the PDF it just generated
in memory. **Save PDF…** writes it only to a new file chosen by the user.
An authorized assistant or MCP report export saves a new receipt in the
book's managed reports directory. The tool returns the file type, page
count, byte count and save status without the path or document contents.
Both save paths sync a private temporary file, publish it without replacing
an existing name and sync the enclosing directory on non-Windows systems.
If the directory sync fails, the PDF is already visible and may be lost
after a system crash. A managed export can also report an error after
writing the PDF if the database commit or MCP book cleanup fails.
If saving is interrupted, check the selected location or the book's reports
directory before retrying. The complete file can already be there even
when the app has not acknowledged the save. Another managed export creates
a separate copy.
The receipt discloses amounts, times, a stable booking reference and a
transaction ID when the typed TXID matches the on-chain evidence and there
is no payment hash or off-chain marker. A recipient can use that ID
to look up public blockchain activity even in **EUR only** mode, which
omits the original quantity, fee and total debit. The receipt omits wallet
labels, balances, addresses, notes, Lightning payment hashes and provider
IDs. Generating it makes no external request.

**Open** hands a saved file or a managed attachment to the system's default
application on request. That application has its own permissions and network
policy.

PDFs are portable. Their internal links stay inside the document. The
final footer links to `https://github.com/bitcoinaustria/kassiber` with
no book data or tracking parameters. Creating a PDF contacts no site. For
source-of-funds exports a disclosed transaction ID may link to its matching
HTTP(S) explorer URL in the frozen disclosure. The PDF renderer never looks
up a new destination or contacts an explorer. Review the saved disclosure
before sharing. A recipient who opens an external link in a PDF viewer
sends the transaction ID to the explorer through their browser, independently
of Kassiber's desktop preferences.

Report PDFs and workbooks identify the Kassiber build by its seven-character
source commit when known. The PDF prints it beside the link and leaves it
out of the URL. CSV bundles, audit packages and source-of-funds bundles
include it in their manifests. Standalone CSV files omit it.

The desktop [source-of-funds overview](source-of-funds-review.md#pdf-layouts)
omits all transaction IDs by default. If you include the target ID, only
an existing link to the matching public explorer can appear with it.
The [payment path](source-of-funds-review.md#payment-path) can include
individually selected ordinary transfers. The compact diagram groups
shared transactions. Lines omit the split by default. Selecting branch
amounts shows proportional bands and reveals the last network fee. Exact
amounts can help identify transactions even without IDs. Publishing both a preparation
transaction and a later spend may link previously separate histories even
when the shared rounds themselves are omitted. Each reference can reveal
other public inputs and outputs. Neither compact layout includes custom
server names. Amounts and dates can still identify a
payment. The local case, machine response and diagrams can contain the
underlying records. Selecting originals for a Minimal bundle shares their
full contents and metadata. Source-of-funds PDF keywords omit the tax
country. The language and formatting of the PDF can still suggest a region.
The PDF is the holder’s declaration. The project
does not authenticate the document or its author. A modified program can
produce a similar document, including the project link and file hashes.

Every `wallets sync` against any of these sends your addresses (or
scripthashes, or gap-limit-scanned descriptor scripts) to whoever
operates that endpoint. They can link the queries to your IP and the
identifying `User-Agent: kassiber/<version>` header. "Bitcoin Austria
operates it" is still third-party from *your* machine's point of view;
"BullBitcoin operates it" and "Blockstream operates it" for Liquid
especially so.

Descriptor wallets are worse than address wallets here: gap-limit
discovery leaks a contiguous run of receive + change scripts, so the
backend sees the wallet cluster rather than just individual addresses.
Silent Payments wallets are different again: ordinary scripthash backends
cannot discover BIP352 outputs. Kassiber requires an explicitly configured
Silent-Payments-capable backend or local scanner and will not silently fall
back to the built-in clearnet defaults.
Server-assisted Silent Payments scans also trust the selected backend for
completeness: if it omits scan candidates, Kassiber cannot independently prove
that a reported-complete range found every payment. Use a local scanner or a
self-hosted SP indexer for accounting-critical books.

Mitigations, in order of effect:

1. Run your own Bitcoin Core and use a `bitcoinrpc` backend (traffic
   stays on-box).
2. Run your own Esplora / Electrs / Fulcrum and use it as an `esplora`
   or `electrum` backend.
3. Deliberately set `--tor-proxy` / `tor_proxy` on each supported backend you
   want routed, including `.onion` Esplora/Electrum/Fulcrum backends, or torify
   the whole process (`torsocks kassiber ...`) / route through a VPN.
4. Prefer `address`-kind wallets over `descriptor`-kind wallets when
   you only care about a fixed set of addresses.
5. Skip `rates sync` and use `rates set` for manual rate upserts.

## Local source-of-funds evidence

[Inspecting one managed record](source-of-funds-review.md#records-and-holder-statements)
reads hash-checked bytes only on demand. The local MIME parser does not run
HTML or load remote resources. Poppler and Tesseract receive bytes on stdin
with fixed arguments. No provider or mailbox is contacted. Inspection results
are candidates. Auto with unrestricted book sharing and Full access authorize
the inspection directly. Approval asks once per inspection. Automatic context reads skip
this tool. The reviewed assignments, file digests and holder statements
are stored in the local case. An explicitly released original includes its
entire contents. Sharing a file with chat follows separate provider settings.

## External requests (complete list)

Transactions and Matches read local observations, reviewed links, cached
quotes and graph references. Opening, scrolling and filtering either
view cannot sync a wallet, fetch a quote or ask a provider. The existing
transaction detail rules apply if you open an individual transaction.

Collateral review uses the book's transactions and cached graph references
locally. It never requests missing parents, watches an address or contacts a
lending platform. The transaction detail panel's existing graph settings apply
independently.

Kassiber HTTP(S) clients normally send `User-Agent: kassiber/<version>`.
The managed Core and Tor installers and private supervisor RPC omit that header.
Managed node progress in setup, Connections and Bitcoin settings uses the
daemon's cached state and local installation information. Displaying progress
never starts a managed node or falls back to public wallet servers.

Connecting an external Core node in the desktop, selecting it in Connections,
or choosing it as default enables status reads for that route. Local preferences
store hashes of the data root and server name, and of the URL, network and
proxy, without credentials. A different route needs its own selection.
Saving an untested endpoint during offline or locked setup, or editing
only the server name, owner or wallet concurrency, grants no status access.
Deleting the connection in the desktop removes the preference. A server
listed in a restored book alone does not grant access.
The [managed Core data folder](backends.md#managed-bitcoin-core) contains
watch-only wallet data outside book encryption. Protect the selected drive.
Kassiber keeps the verified executables or archives, Tor state, local RPC
cookie, data location and a copy of the drive marker under the user's
private machine state root. The marker detects an absent or different
folder. It cannot authenticate an untrusted or cloned drive. A missing
marker blocks new managed wallet requests and stops the running node on
the next check. Stop Core and wait for shutdown before ejecting.

Managed Core normally stops when Kassiber quits. An explicit **Keep Core
running after I quit Kassiber** allows that session's downloads, node
connections and local RPC checks to continue independently. A one-shot pipe
passes the fixed options to the packaged helper. It opens no books and keeps
a separate in-memory egress ledger. Only the current progress snapshot and
a session-specific stop request are shared through private local files.
There is no background control socket. Offline mode and **Stop** still apply.

**Start Bitcoin Core at sign-in** is a separate opt-in. The per-user Linux
XDG Autostart item, macOS LaunchAgent or Windows Startup Apps entry runs
only the installed helper. Windows stores the quoted executable path and
`--node-login` in the current user's Run key under `Kassiber Bitcoin Core`.
Kassiber leaves an existing entry with a different command alone.
It checks both the exact registration and private opt-in, offline mode,
the saved drive and installed packages. A login launch always uses managed
Tor, allows no installer downloads and never syncs a book. Removing the
login item prevents future starts. It does not stop a running node.

A selected proxy must be complete before setup can test or save a connection.
Changing the connection invalidates any pending test result.

| Trigger | Destination | Transport | What the other side learns |
| --- | --- | --- | --- |
| **Find Wasabi**, then a wallet name, when adding a Wasabi connection | the loopback RPC address in Wasabi's own `Config.json` | plain HTTP JSON-RPC with Wasabi's login: `getstatus` and `listwallets`, then `gethistory` and `listcoins` of the chosen wallet, and `getwalletinfo` only after a separate yes to its public keys | nothing leaves this computer. The local Wasabi sees the requests. The login is not saved; the public keys are stored in the encrypted book like any watch-only key |
| Explicit legacy daemon action `ui.backends.detect_core` | loopback Core candidates from the selected or default data folders | authenticated Core RPC health probes | the local Core instance sees a status check. The desktop does not invoke this action |
| **Test and continue**, **Test connection** or **Connect & save** for Bitcoin Core | the chosen Core RPC endpoint | authenticated RPC requests for chain, network, wallet RPC availability, filter and index status | the server learns the login and timing. Cookie authentication is restricted to direct loopback. The desktop saves the file path and keeps the file contents out of the form |
| Connecting or selecting an external Core node as described above | the exact saved endpoint and proxy in the active book | authenticated chain, network and index status plus any required mainnet split check while Connections or Bitcoin settings is visible, about every 20 seconds, 60 seconds after errors | login, IP and timing. No wallet enumeration or filter reads. Closing both views pauses updates. Locking, changing books or endpoints, offline mode and `KASSIBER_NO_EGRESS` invalidate the current result |
| **Enable** for the transaction index after a managed archive offers the option | the same supervised child and its existing peer network | private loopback index and RPC activity checks, restart with the same network settings, index verification and possible rollback | the existing peers may observe reconnection. No installer download or external server management. An eligible running archive checks local index state during its normal progress checks |
| **Install Tor and Bitcoin Core** or **Install Tor and start Core** when the bundle is missing | `archive.torproject.org` | Direct DNS and HTTPS GET for the pinned Tor Expert Bundle | The Tor Project sees IP, time, OS, CPU architecture and bundle version. **Use my Tor** skips this request |
| Start managed Core with automatic Tor setup or sign in with automatic startup enabled | Tor network and a private loopback SOCKS port | After 30 seconds waiting at 5%, Tor retries once with obfs4 bridges and Lyrebird from the verified bundle. Core waits for Tor and uses its SOCKS service. The ledger records Tor launches, not individual circuits | The entry relay or bridge sees the client's IP. Tor state including guard selection persists in the machine-local node folder. Tor logs are discarded after extracting progress. The client stops with the node |
| **Use my Tor** on Start | local Tor service on `127.0.0.1:9050` | SOCKS5 greeting before installation or launch | Checks protocol support only. You must trust the local Tor service. Failure stops this attempt with no direct fallback |
| Approving installation when Core is missing | `bitcoincore.org` | HTTPS GET for one pinned archive, using Tor with remote DNS by default. Unchecking Tor only for this launch permits direct DNS and HTTPS | Tor exit IP or direct IP, time, Core version, OS and CPU architecture. No wallet data |
| Approving installation and start, **Start Bitcoin Core** or enabled start at sign-in | Bitcoin peers selected by Core, plus private RPC on `127.0.0.1:38329` | Onion peers only through local Tor by default. Explicit direct mode allows DNS seeds and direct peers. Inbound listening stays disabled. Local cookie-authenticated status requests run about every five seconds | Peers see timing, protocol version and block requests, plus your IP in direct mode. The ledger records the launch and Kassiber requests. Core's own peer traffic is outside the ledger. Stop and offline mode end all sessions. Quitting the app ends foreground sessions |
| Clicking **Check connections** in the desktop connection indicator or an explicit connection-test action during setup | each configured backend selected by that action | that backend's configured HTTP(S), Electrum, RPC, Lightning, or BTCPay transport | IP, request timing, and the minimum health/status request for that backend; no check runs merely because the backend is configured or displayed |
| Every 5 minutes while the window is visible, once this session has already reached the open book's servers itself: a wallet sync or book refresh, a connection test, or **Check connections**. The first round runs one interval after that first contact | only the backends that book's wallets sync from, as the daemon resolves them (defaults included); never rate providers, exchanges, or other listed services | the same probe as **Check connections**, bound to that book with `expected_scope`, so a round stops once another book is open | the same as the row above, repeated on that interval, which also tells those servers when Kassiber is running. Being online alone starts nothing: launch, opening a book, and display reads never count as contact, and opening another book starts over. There is no separate switch; the panel's **Online** switch (offline mode) stops it. It also pauses while the system reports no network, the window is hidden, or maintenance is running. Results stay in memory for the session and are dropped when offline mode turns on |
| Desktop launch after 10 seconds and every 24 hours while open when the setup / **Settings → Privacy → Allow GitHub update checks** permission is enabled (setup shows it switched on; nothing is saved or contacted until setup finishes with it on); macOS **Check for Updates…** and clicking the sidebar version line run a one-off `kassiber update --once` with or without that permission, or reopen a transfer if one is active | stable builds: `https://api.github.com/repos/bitcoinaustria/kassiber/releases/latest`; prerelease builds: `https://api.github.com/repos/bitcoinaustria/kassiber/releases?per_page=20` (GitHub, one page) | unauthenticated HTTPS GET; redirects refused | IP, User-Agent with the running version, request timing, and that a Kassiber release check occurred; no project, wallet, book, build hash, hostname, device, or installation identifier is sent |
| Desktop **Download & verify** only after a click on a signed newer release | One refresh at the same GitHub API endpoint as the check above, then `https://github.com/bitcoinaustria/kassiber/releases/download/v<version>/<package>` and at most one redirect per request to `https://release-assets.githubusercontent.com/github-production-release-asset/…` | Unauthenticated direct HTTPS GETs. The metadata refresh refuses redirects. The package can continue once with a byte range | IP, User-Agent with the running version on refresh, timing, requested version, platform and package type, continuation offset, no book or wallet data |
| Explicit `kassiber update` while the same permission is enabled, or `kassiber update --once` (the desktop's **Check for Updates…** and version line) without it | matching stable/prerelease GitHub endpoint above | foreground unauthenticated HTTPS GET; redirects refused | same release-check metadata as above. No other CLI command contacts GitHub: the update banner shown by ordinary commands only reads the local cache an explicit check or the desktop wrote, and nothing refreshes it in the background |
| Explicit `kassiber backends trust-certificate <name>`, or **Fetch certificate** / **Trust this server** in the desktop certificate dialog (backend settings, beside a sync error caused by an untrusted or changed certificate, or in the Add backend form after its connection test failed on the certificate) | only that saved backend's server, through its configured proxy; for a backend being added, only the form's endpoint through the form's proxy (and **Trust this server** then re-runs the form's connection test with the pin) | a TLS handshake that stops after the server's certificate and handshake signature are checked; no application data, no backend credentials, no HTTP request to the backend. The configured proxy is still negotiated as for any connection (SOCKS5, or HTTP `CONNECT` for HTTP backends, including the proxy's own credentials). **Trust this server** repeats the handshake once and pins the certificate only if it matches the fingerprint the user confirmed | IP, request timing, the TLS server name (SNI), and that a client looked at the server's certificate. Never on launch, display reads, status, opening Settings, a connection test, or a sync; offline mode and `KASSIBER_NO_EGRESS` refuse it before any connection. Trusting a new backend's certificate saves no backend. Not an AI or MCP tool. See [self-signed certificates](backends.md#self-signed-certificates) |
| `wallets sync` against the built-in `mempool` backend | `https://mempool.bitcoin-austria.at/api` (Bitcoin Austria) | Esplora over HTTPS | IP, User-Agent, scripthashes, query timing, descriptor scan shape |
| `wallets sync` against the built-in `fulcrum` default | `ssl://index.bitcoin-austria.at:50002` (Bitcoin Austria) | Electrum JSON-RPC over TLS | IP, queried scripthashes, query timing |
| `wallets sync` against the built-in `liquid` default | `ssl://les.bullbitcoin.com:995` (BullBitcoin) | Electrum JSON-RPC over TLS | IP, queried Liquid scripthashes, query timing |
| `wallets sync` against the built-in `liquid-blockstream` default | `ssl://blockstream.info:995` (Blockstream) | Electrum JSON-RPC over TLS | IP, queried Liquid scripthashes, query timing |
| `wallets sync` against a user-configured Esplora backend, including the `mempool.space` or `blockstream.info` Explorer API chosen in setup's **Bitcoin server** menu or saved from the Settings **Public servers** list | your configured URL | Esplora over HTTP(S) | same categories as `mempool` above |
| `wallets sync` against a user-configured Electrum backend, including one saved from the Settings **Public servers** list or chosen in setup's **Bitcoin server** menu ([which servers](backends.md#built-in-defaults); choosing one contacts nothing until a test, save, or sync) | your configured `ssl://` or `tcp://` URL | Electrum JSON-RPC over raw TCP/TLS | IP, queried scripthashes, query timing, to whoever runs that server |
| `wallets sync` against a `bitcoinrpc` backend | your configured URL | HTTP(S) POST with Basic auth | nothing leaves your machine if the node is local |
| Successful daemon wallet sync explicitly requested by the user (including a consented Assistant sync), or sync under its enabled automatic-sync feature; follow-up starts after sync returns | only that synced wallet's selected backend, including an explicitly chosen default; no fallback to another server | existing Esplora HTTP(S), Core RPC, or Electrum transport, with its proxy policy and no redirects | transaction IDs and spent previous-transaction IDs from that wallet's incomplete graph rows, IP and request timing; at most 50 transactions and 250 uncached prevout fetches per pass; launch, display, status and idle paths do not grant this access |
| Opening a transaction in the desktop's detail panel whose stored graph lacks spent-output amounts (or inputs and outputs), while **Settings → Privacy → Load transaction details automatically** is on (the default) and offline mode and `KASSIBER_NO_EGRESS` are off; the owner-approved exception to "display reads send nothing", because the user already syncs that wallet through that backend | only the backend that transaction's own Bitcoin on-chain wallet syncs from (its chosen backend or the book default it uses), and only once that wallet has synced; never another backend in its place, never for Liquid, Lightning or never-synced wallets. A transaction of a wallet without such a backend (BTCPay's wallet history, a file import, an exchange) is looked up only if the row itself names its Bitcoin transaction: owner-approved on 2026-12-25, it asks the servers the user marked as run by themselves (**Who runs it → Me**, `infrastructure_owner = self`), the book's default first, and the next of them only when one has no answer; with none marked, the one Bitcoin server the user chose (the book's default, else the only one they added), also when someone else runs it, and no second one. Several added servers without a default are no choice. A shipped server counts as chosen once picked in setup's **Public servers** or set as default; until then it is never asked, and with none chosen nothing is sent | existing Esplora HTTP(S), Core RPC, or Electrum transport through `kassiber-net` with a narrowly scoped grant, its proxy policy and no redirects; 6-second budget, at most 250 uncached prevout fetches | the transaction id and the ids of the transactions it spends, IP and request timing (which tells that server which transaction the user opened); local, stored and cached references answer first, and the sanitized result is cached so reopening sends nothing. One request per transaction opened; the AI's graph tool, MCP and the CLI cannot ask for it. Rows without such a backend keep the explicit **Look up on-chain** |
| **Live updates** on a wallet's **Details** tab in the desktop, one switch per wallet, off by default. While it is on, Kassiber connects when the book is unlocked and online, also after an app start, and tries again after a lost connection (10 seconds, growing to 5 minutes) | only the Electrum server that wallet uses, while it is marked as operated by you; the switch covers this wallet's keys on this server, and a change to either turns it off. Never a public server's built-in entry, another backend or a wallet with a second source such as BTCPay | one standing Electrum connection per server through `kassiber-net` with a narrowly scoped grant and its proxy policy: script-hash subscriptions and a ping each minute; then the normal sync of that wallet alone whenever the server reports a change, and once after connecting. No graph lookup, prices or fallback follow | IP or proxy address, how long Kassiber is unlocked, which receive and change scripts belong together, including the unused ones the last sync already asked about, and sync timing. Switching off, locking, switching books, offline mode and closing Kassiber end the connection; `KASSIBER_NO_EGRESS` prevents it. The Assistant, MCP and the CLI cannot start it. The switch is saved on this computer, not in the book or its backups |
| Expanding **Raw transaction** in desktop **Details** when the book does not hold the transaction's bytes, while the same **Load transaction details automatically** setting is on and offline mode and `KASSIBER_NO_EGRESS` are off | only the Electrum server that transaction's own Bitcoin wallet last synced from, while it is still the wallet's server and marked as operated by you; a default changed since that sync is not asked, and there is no fallback | Electrum through `kassiber-net` with a narrowly scoped grant and its proxy policy; 6-second budget | IP or proxy address, request timing, a genesis header request and, only once that header shows the right network, the transaction ID |
| Explicit **Acquire observations** confirmation, CLI `chain-analysis acquire apply --plan …`, or once-only consent to the Assistant's acquisition tool (full agent access only) | only the backend and proxy bound into that plan | bounded, genesis-checked Esplora HTTP(S), Core RPC, or Electrum requests; HTTP redirects refused | selected transaction IDs and queried ancestors/spenders, query timing and IP; the plan itself, local graph queries, PSBT analysis and dataset imports make no network requests |
| Exporting a source-of-funds PDF with **Include Kassiber Proof** or `--proof`; an export without it asks nobody | only the Electrum server each wallet on that path last synced from, never a default or another server, and never for a wallet that has not synced | genesis-checked Electrum requests through `kassiber-net` with a narrowly scoped grant and the server's proxy policy, within 90 seconds; when a paired payment lacks steps in the book, at most 40 further transactions up to four steps deep | IP or proxy address, request timing, the IDs of that wallet's transactions on the path, those of steps it looks for before them, script hashes of coins the path itself takes where a block height is unknown, and 2,048-block header ranges; so that server can tell these transactions belong together. It hears of no transaction or address of a wallet that syncs elsewhere. Offline mode and `KASSIBER_NO_EGRESS` refuse it |
| **Look it up** on the timeline card **Follow the coins**, after the card has named the server; preparing the card sends nothing | only the Bitcoin server that payment's wallet syncs from; for a wallet without one (an exchange account, a file import) the server another synced wallet of the book uses, or else the default, named on the card as such | genesis-checked Esplora HTTP(S), Core RPC or Electrum requests: at most 100 requests for 30 transactions within 20 seconds; HTTP redirects refused | the payment's transaction ID, the outputs followed and their addresses, up to six later transactions deep, query timing and IP; refused in offline mode and under `KASSIBER_NO_EGRESS`. A changed payment or server needs a new look at the card |
| `wallets sync` for a `silent-payment` wallet with a local scanner file | local filesystem path configured by you | local file read | no network request by Kassiber; scanner output and detected Taproot outputs stay local; on POSIX the scanner file must be user-owned and `0600` |
| `wallets sync` for a `silent-payment` wallet in server-assisted mode | your explicitly configured HTTP(S) SP-capable backend URL/path | HTTP(S) POST through that backend's proxy setting, if any | IP, User-Agent, scan request timing, scan birthday/range, the watch-only `sp()` scan material needed by that backend, and scan completeness depends on that backend not omitting candidates |
| Explicit CLI `rates sync`; desktop **Refresh BTC price** / **Rebuild pricing cache** / the Exit tax page's **Fetch current price** (shown only when today's BTC price is missing) after **Settings → Market data → Allow live minute-rate lookups** is enabled; or background freshness after that same narrowly scoped setting enables it | configured provider (`mempool` backend, Coinbase Exchange, or CoinGecko) | unauthenticated HTTP(S) GET | IP, User-Agent, which fiat pair and window. Dashboard display, report generation, and cached-rate reads never fetch a rate |
| Desktop **Load prices** (Settings → Market data) or **Load prices from Kraken** (a missing-price card in Review), `ui.rates.history.fetch`, CLI `rates sync --source kraken`, or the assistant's `ui.rates.history.fetch` after the user approves that call, allowed the tool for the chat or gave full access ([price history](price-history.md)) | `assets.kraken.com`, then `api.kraken.com` | unauthenticated HTTPS range requests for the price archive's directory and the hourly files of the coins concerned, then public candles of each coin | IP, User-Agent, request timing, and which coins and currency; no date, amount or identifier of a transaction. Showing which coins lack a price reads the book only; offline mode and `KASSIBER_NO_EGRESS` refuse it before any connection |
| Desktop **Load approximate prices** (Settings → Market data, or a missing-price card in Review, once Kraken has none), `ui.rates.history.fetch` with `provider: "defillama"`, CLI `rates sync --source defillama`, or the assistant's call after the user approves it ([price history](price-history.md#coins-kraken-has-no-price-for)) | `coins.llama.fi` | unauthenticated HTTPS requests for each coin's prices since 2017, and for a euro token's in a euro book | IP, User-Agent, request timing, and which coins; every request covers the same span, so no date, amount or identifier of a transaction. Never asked without this press; offline mode and `KASSIBER_NO_EGRESS` refuse it before any connection |
| Explicit exchange API import/sync after configuring that exchange connection: CLI `wallets sync-<kind>`, desktop **Sync now** (also right after **Create connection** when its import box is ticked), or an explicit active-book refresh (Entire book or Rescan entire book in the title-bar menu, Cmd/Ctrl+R, Cmd/Ctrl+Shift+R or the command palette's refresh and rescan actions), which syncs every exchange wallet with a key after the book refresh (Rust backend) | the configured Kraken, Coinbase, Binance, Bitpanda, Bitvavo, Bitstamp, Bitfinex, Bitcoin.de, or Coinos API | authenticated HTTPS (plain `http://` only to this computer, or to a `.onion` address through a proxy on this computer; see "BTCPay and exchange keys never go over plain HTTP" below); read-only signed requests (Bitfinex: signed POSTs to its read-only `/v2/auth/r/` endpoints; Coinos: `GET /payments`, then `GET /invoices` (stored as [merchant evidence](coinos.md#merchant-invoices); never in the key check), with the read-only token as a bearer token, sent only after its decoded payload shows the read-only id, so the main token never leaves the machine; its error answers are reported by status alone, never by body), bounded in pages, rows and one hour. Coinbase sends a fresh short-lived ES256 bearer JWT bound to the method, authority and path. Its private PEM stays local. Bitpanda first reads the key's scopes (`GET /v1/api-keys/current`), then assets, currencies and operations. If a booked transaction names an unlisted asset, Kassiber can resend its asset UUID in a batch to the same `/v1/assets?id=…` endpoint. A Binance sync checks `/sapi/v1/account/apiRestrictions` before history and reads card buys and BTC's deposit, withdrawal and dividend history and the Convert history (`/sapi/v1/convert/tradeFlow`) in Binance's time windows, about 220 signed `GET`s from July 2017 to now, then the spot account (`/api/v3/account`). A Kraken sync whose ledger has a BTC deposit or withdrawal with a `refid` then reads Kraken's BTC funding status (`/0/private/WithdrawStatus` and `/0/private/DepositStatus`, each `asset=XBT` paged by cursor) for their on-chain txids and Lightning rail; a key without those permissions only leaves the rows without them ([Kraken API](imports.md#kraken-api)). A Bitstamp sync whose history has a BTC deposit or withdrawal then reads its crypto transactions (`/api/v2/crypto-transactions/`, paged by `offset`, 1,000 a page) for their on-chain txids and withdrawal destinations; a key Bitstamp refuses them only leaves the rows without them ([Bitstamp](bitstamp.md#crypto-transactions)). A Bitvavo sync (never the desktop's asset preview or key check) whose history has a BTC deposit (or withdrawal) then reads `/v2/depositHistory` (or `/v2/withdrawalHistory`) for BTC, paged by `end` in 1,000s, after the balance, for the chain txid and payout address of a uniquely correlated row; a history the sync refuses never reaches those reads ([Bitvavo](bitvavo.md#api-sync)) | IP, account/API-key identity, request timing, and the account-history range requested; Bitvavo's sync also reads the BTC spot balance (`/v2/balance?symbol=BTC`), Bitstamp's the account's BTC balance, Bitfinex's its wallets (`/v2/auth/r/wallets`), after the history, Bitcoin.de's the key's granted methods (`/v4/permissions`). A failed page can be [retried](rust-exchange-sync.md#retrying-a-page) within the same action and budget. Saving a key alone, the wallet page, coverage reads, startup, timers, opening the refresh menu, background freshness and the assistant send nothing (only an explicit full-book refresh includes exchanges). See [exchange connections in the desktop](exchange-desktop.md) |
| Desktop **Test connection** in an exchange API setup (Rust backend) | the chosen exchange's API | authenticated HTTPS (the same plain-`http://` exceptions as the sync): Kraken's first `TradesHistory` and `Ledgers` pages, Coinbase's first accounts page using a signed JWT, Binance's `apiRestrictions`, Bitpanda's `GET /v1/api-keys/current` scope check, currencies and one operations row, Bitvavo's BTC balance and one history row, Bitstamp's BTC balance and one user transaction, Bitfinex's permissions, one BTC ledger entry and its wallets, Bitcoin.de's permissions and one statement page, or Coinos's `GET /payments?limit=1` and `GET /me` (which the read-only token must be refused) | IP, API-key identity, request timing and the sampled reads, with [bounded retries](rust-exchange-sync.md#retrying-a-page). Bitpanda's label, IP list and shortened key are discarded. The check saves nothing and offline mode prevents all requests |
| Desktop **Add connection → Coinos**: **Check** with a read-only token pasted (`ui.connections.coinos.discover`), and **Add Coinos** with **Import the history right after adding** ticked (`ui.connections.coinos.create` with `sync`, the account's first sync) (Rust backend) | the Coinos API (`https://coinos.io/api` or the self-hosted URL) | authenticated HTTPS with the read-only token as a bearer token, sent only after its decoded payload shows the read-only id: Check sends `GET /payments?limit=1`, `GET /me` (which must be refused) and one `GET /payments`; the first sync is the account's **Sync now**. A coinos v3 export and the Savings key are read locally; the guide (`key_guide`) and opening the setup send nothing | IP, the token, request timing, and the account's payment list; Check writes nothing and its consent ends with it, and offline mode refuses it before any request ([Coinos desktop setup](coinos.md#desktop-setup)) |
| Desktop **Add connection** with immediate history import for a new exchange wallet | Kraken, Coinbase, Bitpanda, Bitvavo or Bitstamp | `ui.connections.exchange.preview` reads history under the submit action. It includes the Bitpanda scope and asset reads above, skips balance and funding lookups and can reuse the same data locally for a Bitcoin-only preview. Creating with a preview token starts a separate first sync. Binance, Bitfinex, Bitcoin.de and Coinos skip the preview | IP, key identity, request timing and the history read during preview and again at sync, with bounded retries. Preview saves nothing. Its consent ends on return, and an offline or revoked action cannot continue |
| Explicit BTCPay, Lightning, or other configured service sync; or background freshness after its matching source class is enabled in Settings | the configured service | its configured HTTP(S), RPC, or proxy transport | IP, request timing, and the service/account identifiers required by that integration |
| Explicit desktop **Import stores** in BTCPay setup | the selected BTCPay instance and the sync backends of new and linked wallets | the same reads as a manual wallet refresh, including other stores mapped to those wallets | Invoice, payment and payout reads use the selected key. Under **Advanced settings**, turning off **Refresh wallets after setup** saves routes and reads available records without refreshing booked wallets. Selecting stores alone sends nothing. |
| Explicit BTCPay **Check key and stores** during setup, or CLI `btcpay inspect` / `btcpay setup` | the BTCPay server of that instance | Greenfield HTTP(S) GET through the instance's proxy setting | IP, request timing, the API key, and that Kassiber read the server version, the key's own permissions, the store list, each store's enabled payment methods, and the first receive addresses BTCPay previews for on-chain store wallets. On a Bark-capable server, setup also checks the Bark wallet endpoint for a Lightning store that omits Ark checkout if wallet-history permission is available or unknown. For a store with the Cashu plugin enabled, setup reads the plugin's settings (payment mode, trusted mints, fee limits) and keeps only the mode; a payment-ledger sync of such a store reads them again when the book tracks a Lightning wallet that may receive its converted ecash. Otherwise Kassiber never requests payment-method configuration (derivation schemes, Lightning connection strings); preview addresses stay in memory for local wallet recognition. BTCPay wallet and payment-ledger syncs also read that store's invoices, payment requests, and payouts; a sync of a store's on-chain wallet then reads the coins that wallet holds now (one request, owner-approved on 2026-12-24; [kept for display only](backends.md#coins-of-a-btcpay-wallet)). **Confirm and sync Bark** or an explicit CLI `convert_bark@ID` fetches those records and the chosen store's complete Bark wallet history. Reviewing the switch and CLI dry runs use setup inspection and local ledger data only. `btcpay key-url` and the desktop key link make no request; the user's browser opens BTCPay |
| `ai models`, `chat`, or **Check** / **Check all** in Settings → Assistant against a configured remote/TEE provider after setup/settings acknowledgement | your configured provider URL or CLI provider | OpenAI-compatible HTTP(S) (the Responses API or Chat Completions, per the provider's API format) or the configured local CLI's own transport | prompt/tool context (with full agent access, workbook excerpts and matches, attached images and PDF text or page images of the chat), model request metadata, IP/provider account context according to that provider. A Settings check sends no prompt; it starts that one provider's CLI (version, sign-in state, models) or lists an HTTP provider's models. An `auto` provider whose server has no `/responses` gets the same turn once at `/chat/completions` of the same base URL. The model picker and Settings do not auto-poll providers or run a timer; opening Settings reads only the daemon's cached results. Remote model discovery and checks fail closed until acknowledgement on both the desktop and the CLI (`kassiber ai providers update <name> --acknowledge`) |
| Clicking **Test connection** in the assistant setup (Settings → Assistant → Add or edit provider, or the Assistant page and panel while no model is chosen; `ai.test_connection`, for the values in the form), or `kassiber ai providers test <name>` for a saved provider after acknowledgement | the base URL being tested, or the CLI provider | the provider's model listing, then, for an HTTP provider with a model to ask, one fixed request to `/responses` and, if the server does not speak that format, `/chat/completions`, each repeated once without the tool if the tool is refused | IP, the API key, request timing, the model listing request, and one fixed prompt, `Reply with OK`, with at most 16 output tokens, one trivial `connection_check` tool definition and no book data, which the provider bills as a tiny generation. A CLI provider gets only its status and model probe. Nothing is sent on its own: the click or command is the trigger, a switched-off saved provider is refused, and offline mode refuses every provider not marked local. A target off this device (anything but a provider marked local at a loopback URL, CLI agents included) is refused before any request until it is acknowledged: the form's checkbox, sent as `acknowledged: true`, or the saved remote or TEE provider's own acknowledgement. A Chat Completions endpoint that refuses `store: false` gets the fixed prompt once more without it, reported as `store_accepted: false`; no chat is sent that way unless the user chooses `omit_store_field` |
| A CLI proxy provider (`kind: "cli_proxy"`, [CLI proxy providers](ai-cli-proxy.md)): **Test & discover** in its provider form, **Refresh models** on its Settings row, saving a new CLI proxy or one whose address or key changed (one listing as part of that save), `kassiber ai models` or `kassiber ai providers test`, and chats with it, after acknowledgement | the proxy's base URL you entered (no default address; typically loopback or a tailnet host) | `GET /v1/models` with the proxy's optional client key as `Authorization: Bearer`, then, for a chat or a test with a model, `/v1/responses` (Codex models) or `/v1/chat/completions` (every other known family), always with `store: false` | IP, the client key, request timing, the model list request, and, for chats, the prompt and tool context; the proxy forwards prompts to the upstream services of the subscriptions signed in to it (Anthropic, OpenAI, Google, …) under those accounts. Never on launch, display reads, Settings, idle or provider edits that keep the address and key; the management API and its key are never used. A chat reads each model's format from the list saved by the last of these explicit actions and contacts nothing to find it |
| A Claude chat turn the user sends with **Fast** on (the `opus` alias, Claude Code 2.1.205 or later), in the desktop or with `kassiber chat --fast` | `api.anthropic.com`, Claude Code's own fast-mode availability check, in addition to the CLI's normal inference destination; the check does not follow `ANTHROPIC_BASE_URL`, so it leaves even when inference goes through a gateway | HTTPS from the Claude CLI process, through the CLI's configured HTTP proxy, with the CLI's credential | IP, request timing, the Claude account or key, and that fast mode was requested. Kassiber passes `fastMode: true` only on such a turn; status checks and model listing pass no fast setting, and every other turn passes `fastMode: false`, so none of them turns fast mode on in the CLI |
| Clicking an external documentation, explorer, release, or evidence link | the selected URL in the system browser | browser HTTP(S) | normal browser IP, cookies, referrer policy, and request metadata; Kassiber never preloads those pages |
| A network question to one Bitcoin backend: the assistant's `ui.backends.query` after the user approves that call, an MCP agent's `backends_query` (row below), or a direct `ui.backends.query` daemon request | only the named backend, else the book's default; a Bitcoin Core RPC, Esplora or Electrum backend, never Liquid, BTCPay, Lightning or exchanges, and no fallback to another server | that backend's configured transport and proxy, with the fixed reads listed in [asking a backend](backends.md#asking-a-backend); each request at most 10 seconds, 30 seconds in all | IP, request timing, and which question was asked: a block height or hash, or a txid, tells that server what the user looked up. A question the backend kind cannot answer contacts nothing. Never an automatic context read; offline mode and `KASSIBER_NO_EGRESS` refuse it before any connection |
| A holdings check of one chain-synced wallet: `kassiber wallets checkpoints check`, the assistant's `ui.wallets.checkpoints.check` after the user approves that call, an MCP agent's `wallets_checkpoints_check`, or a direct daemon request ([checking against a backend](balance-checkpoints.md#checking-against-a-backend)) | only the named backend, else the book's default; Bitcoin Core RPC, Esplora or Electrum on the wallet's network, no fallback | that backend's protocol (`gettxout` per coin; Esplora `scripthash/<hash>/utxo` or Electrum `blockchain.scripthash.listunspent` per known script; the tip before and after) | the backend learns every coin (Core) or every script (Esplora, Electrum) the book knows for that wallet, linked to one connection; use your own node |
| consented AI tools inside `chat` or the desktop Assistant: those that mutate the book (`ui.wallets.sync`, `ui.wallets.checkpoints.check`, `ui.rates.rebuild`, `ui.rates.history.fetch`, `ui.maintenance.run`, `ui.rates.latest`) and those that only read but do so off-machine (`ui.connections.node.snapshot`, `ui.backends.query`) | the backends/rate sources of the rows above | as in those rows | as in those rows — tool consent is also network consent for that row. Approval asks before network tools. Auto lets an explicit maintenance call use only the book’s enabled report refresh and source classes without a new prompt. Forced sync and other network tools still need approval. Full access authorizes available network tools. Chat reads never start automatic maintenance |
| An external agent's MCP tool call, only at the user's chosen MCP grant of `operator` or above, approved by the agent host: `wallets_sync`, `maintenance_run`, `rates_rebuild`, `rates_history_fetch`, `rates_latest`, `connections_node_snapshot`, `backends_query`, `wallets_checkpoints_check`, and with full agent access `chain_analysis_acquire_apply`, `chain_analysis_sources_run`. Two of them only grant later egress: `maintenance_configure` can turn on the book's background refresh and report-read sync, whose rows above then apply to the desktop, and `chain_analysis_sources_authorize` stores a recurring acquisition permission the desktop daemon then uses under the acquisition row above | the backends/rate sources of the rows above | as in those rows | as in those rows. These tools carry `openWorldHint: true`; offline mode and `KASSIBER_NO_EGRESS` still block them. Launch, `server/discover`, `tools/list`, and every other tool make no request at any grant, even with the book's report-read sync enabled, and a `read` grant reaches none of these tools. See [MCP](mcp.md) |

[Desktop exchange reads](exchange-desktop.md#consent-and-privacy) run only
for the initiating action. The daemon gives each worker the selected
provider's request data and revocable network grant. The open database
and its passphrase stay with the book. Editing or dismissing a test,
discovery or preview sends a local cancellation identified by request ID
alone. It stops retry waits and closes the active HTTP socket. Closing
an already submitted save leaves its job running. The desktop offline
switch revokes ongoing reads, as do lock, book replacement and shutdown.
A changed backend or wallet scope invalidates an outstanding sync.
No automatic retry starts after reopening the book. The desktop receives
only the number of HTTP attempts and remaining pause in seconds as
[progress](daemon.md#exchange-and-coinos-reads). These counters live in
memory for that action and add no provider requests.

Pending or recovered sync jobs are not stored network permission. Automatic
jobs recheck the current source-class and triggering-feature settings before
starting transport work; disabling either cancels that work. A manual refresh
executes only the jobs selected by that action, including its prefetch stage.
An already transmitted request cannot be recalled.
Saved freshness cancellation is rechecked before each subsequent compatibility
HTTP request or Electrum batch, including active-book prefetch. Network workers
wait for that check on the thread owning the book's SQLite connection.
Each multi-wallet sync limits simultaneous wallet fetches per configured host.
The public defaults are one Electrum wallet and two Esplora wallets. See
[parallel wallet syncs](backends.md#parallel-wallet-syncs) for overrides and scope.
The transport reads the live offline preference before sending a request,
including on pooled HTTP sockets.
HTTP retry backoff with an active cancellation check sleeps in at most 100 ms
slices and rechecks between slices; it keeps the same retry and total-wait caps.
Native BDK/LWK Electrum observers check before opening connections, between
SDK calls (including tip/header reads and repeated scans), and between observer
identities. A BDK `full_scan` or `sync`, or LWK `full_scan_to_index`, already in
progress cannot be interrupted through the pinned BDK/LWK crates: all requests
inside that call may finish after cancellation, but no later SDK call or identity
starts and its result is not applied. Esplora uses the compatibility transport
on both chains and retains its per-request checks.
Graph follow-ups use an in-memory grant tied to the successful sync, active book,
wallet configuration and backend. They recheck cancellation, the no-egress switch,
and any automatic-sync permission before transport and cache writes. Locking or
switching projects discards pending grants; persisted jobs cannot grant access
on restart. Only sanitized public references enter the existing local graph cache;
they establish neither ownership nor accounting facts.

The desktop's automatic graph lookup from a wallet's own backend
(`ui.transactions.graph` with `lookup: "wallet_backend"`, row above) has no
grant to keep: the daemon decides per request. It reads offline mode (failing
closed on an unreadable preference), `KASSIBER_NO_EGRESS` and the owner-only
preference file `<state root>/config/wallet-backend-lookup.json`
(`KASSIBER_WALLET_BACKEND_LOOKUP_FILE`; missing means on, unreadable means off)
before choosing a backend, then resolves only the wallet's own sync backend from
its stored configuration. For a wallet without one, a row that names its Bitcoin
transaction goes to the backends marked `infrastructure_owner = self`, or with
none marked to the one server the user chose, whoever runs it. Every other case
is refused without a request. Payment hashes and VTXO ids are never sent. The
`kassiber-net` gate rechecks offline mode and `KASSIBER_NO_EGRESS` for each
connection. The desktop sends it only for the transaction open in the panel,
once per transaction, and never from headless tooling; switching transactions
starts no new request, though one already sent finishes. The assistant's graph
tool accepts only a transaction reference, so neither this lookup nor the
explicit one is reachable from AI, MCP or the operator broker.
`crates/kassiber/tests/graph_wallet_backend.rs` proves against loopback fakes
that offline mode, `KASSIBER_NO_EGRESS`, the preference turned off or damaged, a
never-synced wallet, a wallet without a chosen server and plain reads contact
nothing, and that an allowed lookup contacts only the wallet's backend, or for a
wallet without one only the user's own servers, else the single chosen one,
including when it fails.

Expanding **Raw transaction** follows the same rules with a narrower choice of
server (`ui.transactions.raw` with `lookup: "wallet_electrum"`, row above). The
section reads nothing until it is opened. Stored bytes always answer first.
Loaded bytes stay in the open panel: they are not written to the book, enter no
shared read cache, log or diagnostic, and are dropped when the section closes,
the transaction or book changes, or amounts are hidden. **Copy hex** is the
only way out of the panel and uses the protected clipboard. The read is
desktop-only.
`crates/kassiber/tests/raw_transaction.rs` proves the refusals and the choice
of server against loopback fakes.

Raw transport checkpoints, including cached script and transaction memberships,
remain in local source state. Sanitized job results and desktop/AI freshness
responses omit these containers before projection.
The same projection covers control results from freshness pause and resume;
those actions retain the private checkpoint locally for the next sync.

The Rust freshness source/admission prerequisite only reads local state. It
creates no consent grant, recovers no jobs and contacts no backend, even when
saved configuration selects a loopback server. Admission rejects the entire
selection when an enabled source has no executor. The three daemon sync/freshness
routes also admit default local journal refresh. Journal refresh performs no
network I/O.

The internal Rust freshness executor consumes an admitted plan under its
foreground slot. Its once-only request grant binds to that exact plan;
missing, foreign, revoked or cancelled requests refuse before queue writes.
Enqueue-only execution creates no client. Explicit execution uses the existing
`kassiber-net` gate for every transport and rechecks scope, cancellation,
revocation and offline permission around fetch and atomic publication. An
offline/no-egress refusal records a failed, report-blocking job. The native
request runner services cancellation, source controls and offline
changes while fetching; switch, lock, shutdown and EOF cancel/revoke and join
its connection owner before releasing the book. Used request identities cannot
create another grant. Source-control results redact private checkpoints,
including the result container.

The runner carries private successful-job graph grants separately
from the response and publishes them into a bounded in-memory mailbox only
after the terminal record is written and flushed. Request cancellation or
revocation and book/lock/shutdown/EOF boundaries discard that authority. Grant
checks bind the successful job, database, active book and network binding,
wallet configuration and selected backend. Admitted native product requests
automatically arm the graph worker. It opens and closes its own connection,
receives one temporary SQLCipher session secret and drops it immediately after
opening. It rechecks the grant and current offline/no-egress permission between
Electrum batches, around HTTP retries and before cache writes. Lookup is limited
to Bitcoin Esplora/Electrum references through `kassiber-net`, with no alternate
backend fallback. Automatic mailbox consumption retains the terminal-flush
barrier and cannot recover authority from a saved job or backend configuration.
Restore and authenticated passphrase rotation also quiesce the workers before
retirement or replacement.
Execution test kinds exist only in guarded builds, with no new renderer or AI
allowlist entry. Disposable-loopback regressions verify empty attempt and egress
buffers before consent and under pretransport fences. Worker failure events
expose fixed error categories rather than database or backend error details.

Native Electrum graph decoding also checks the computed transaction ID before
using a response or caching a parent.

[Desktop chat sharing](ai.md#sharing-in-desktop-chat) defaults to Auto.
Minimized tool failures can include a recognized reason such as a missing
reference or a report blocked by quarantine, fixed guidance and an invalid
parameter name from the tool schema. Free-form error details stay local.
Approval minimizes results everywhere. In Auto an unrestricted cloud, CLI
or LAN provider can receive selected current-book financial data without
another prompt. This includes wallet and account names, wallet and
transaction IDs, dates, amounts, fees, balances, cached prices and report
figures. Ordinary results omit notes, counterparties and attachment contents.
For a question with a staged spreadsheet, Auto with book sharing can also
send filtered column headings and rows to the selected unrestricted model
without a separate prompt. This includes text and formulas in those rows.
Auto can also send detailed review cases, financial search matches and
totals, transfers, journal entries, reports, redacted evidence, document
records and source-of-funds details to that provider. A match can link a
search term to a person or transaction. Auto can change prices and tax
classifications, match exact transfers, apply validated additive imports and
save local analysis files. Choose Approval to review disclosures and writes.
An ordinary Auto transaction question skips evidence checks. Adding a file
to a transaction does not give the model access to the original folder.
Choose Approval to review financial details first. Auto permits detailed
access on configured loopback local and acknowledged confidential routes.
These routes can include files with a typed question. Desktop chat treats
a cloud-tagged model or a cached remote model on a local endpoint as
remote for disclosure, offline mode and the answer receipt.
Full access authorizes every available tool without prompting,
including network calls and reads across books in this workspace. It
permits detailed results within provider limits. Under a provider
restriction or an explicit private override, Full access withholds details
beyond automatic summaries without prompting. These choices do not verify a provider’s infrastructure.
Private still sends conversation text, file types and local summaries to
the selected model. For a ledger attachment, the daemon keeps the plan
and file digests locally and gives the model a single-use plan reference
for this answer. An unrecognized layout can prompt you to share just
the proposed column names. The check rejects apparent preambles and
data-shaped headers. Ordinary text in a header can still identify people
or accounts. Read the actual list before sharing. Declining also blocks
further detailed table reads from reaching the provider in this answer.
Sharing a detailed result once lets the model quote it in subsequent chat history.
Send and Enter submit directly to the selected model. Check the destination
and mode before sending history or attachments, including in restored chats.
Switching models alone sends nothing and holds previously queued questions.
A local AI endpoint can itself forward data off the device.

Private summaries can include counts for a selected subset, quarantine
reason codes, attachment row numbers, issue codes, unused column positions
or names of fields
verified after saving. Even counts can identify activity in a small book.
Auto can show rankings and totals on this device. The result card
stays separate from model text and follows local chat history settings.
The model sees the count, display status and any tie flag. A unique
ranked observation can also return a temporary reference for a local
note or tag edit. The reference does not reveal the transaction ID. An
explicit provider analysis request still follows the recipient policy.
In Approval, or when provider restrictions or explicit private sharing
apply in Auto, review ranked results and totals before sharing them.
An identical approved compact result can be repeated within that answer.
A lookup by the approved ID can return the unchanged identity fields
from that preview. A single preview can include multiple compact
transaction results requested together. The decision covers every
displayed result for that answer and grants no access in later turns.
Declining transaction details withholds unsent rows in the same batch and
later row lookups, including price coverage and report rows, for that
answer. Earlier disclosures cannot be recalled.
An edit still has its own authorization.

An ordinary AI workbook export respects the requested wallet scope.
Explicit verification adds a whole-book appendix. In Approval and Auto,
that appendix, proofs, confirmations, audit packages and source-of-funds
exports require approval per call. No report export creates a lasting
permission, even when the save fails.

A bare table check runs the analyzer locally and withholds filenames and
sample cell values in every mode. If mapping needs help, the model can
request filtered column names. Approval and Auto ask first. Full access
can send them directly. A typed request can share more file details.
Chat can preview the latest import directly in any mode, or use an opaque
reference from a minimized history lookup for one answer. Both previews
share rollback counts and flags without disclosing the batch ID. Neither
can authorize deletion.
A bare PDF or image check withholds the original from the chat
model even in Full access. That mode authorizes the local reader and
can send its extracted rows and summary to an unrestricted chat provider.
Approval and Auto ask first. Review the recipient before widening access
in a later message.
After a round limit, choosing **Keep going** can send the same recipient
a memory-only list of tool names and outcome codes. No arguments, results
or prior approvals are carried in that note.

The model interprets requests like “counts only” or “do not edit”.
The words do not change permissions, clear history, or prevent network
calls. In particular, Full access lets a model that misunderstood you
request detailed results or make changes. Use Approval to review details
and changes. Start a new chat to leave earlier answers behind. A local
book check still sends your question to the selected provider.

Readiness and quarantine tools default to flags, counts and known current
reason codes. The model can request details under the active sharing
policy. Transaction count requests return no rows. A summary can reveal
individual amounts when only one transaction matches.

Linux runs a sealed in-memory copy of the embedded OI Kit worker.
It requests an executable memfd and stops if kernel policy forbids it.
OI Kit includes transitive HTTP dependencies. The worker enters the OS
sandbox before reading its first request and receives no provider credentials.
Only the host can use the configured provider through the network gate.
Packaged macOS builds launch the separately signed `kassiber-oi` beside
the CLI. Missing files and symlinks stop launch. Windows and unbundled
macOS builds stage the embedded executable alone in a temporary directory
and remove it after the process exits.
The agent receives the round limit, offered tool names, turn-local call
references, success flags and byte lengths for eligible reads through pipes.
The host substitutes a fixed rejection name for unoffered tools. It keeps
the provider settings, tool schemas, prompt, conversation text, original
call IDs, arguments and result payloads. The provider still receives the
schemas and conversation allowed by the user's settings.
The host checks each request against the original call and the tools
offered for that request. The agent can request omission of old eligible
read results from HTTP replay. It cannot supply replacement text, drop
receipts or alter provider IDs. The selected model can still see the results
permitted by the sharing settings. Launch or sandbox failure stops the turn.

[Local calculations](ai.md#local-calculations) use the ordinary tool loop
for arithmetic on model-supplied values and previously shared results.
With an unrestricted provider, Auto and Full access also allow results
from permitted book, worksheet and cached price inputs. When Auto limits
a read, the host applies the same field selection, disclosure preview and
refusal rules as a direct read before the program sees any values.
Any permitted value could appear in the result. The host redacts the
result before returning it to the provider. Correctable errors return
fixed guidance without interpreter messages or cell contents.

For new inputs under Approval, explicit private sharing or a restricted
provider, and for signing rules, charts and documents in every mode,
the host ends inference before collecting the inputs. No result or
failure signal from that step goes back. Syntax checks run separately
without loading those inputs.

A fresh, pipe-only Boa process sees the generated program. It can receive
the last read already sent to the model, up to four redacted local book
projections, or aliases, counts and key slots for local signing-rule
analysis. The latter requires full provider agent access and a scoped or
full tool profile. It runs without a prompt even in Approval and Auto.
Kassiber reads the counts under the frozen book scope, after closing the
provider, without granting consent to share signer details. The four-read
option accepts only reviewed read tools in the
current catalog. The only file input is a bounded table from a staged
chat attachment, selected by reference and sheet with full provider agent
access and a scoped or full tool profile. The host rejects wallet material
and never runs workbook formulas. The same access allows a separate sandbox
to return timestamps for a single declared price pair. The host supplies
local cache observations to the final program. No read can write, refresh,
access the network or cross books. The program has no live access to
the book. It cannot grant permissions or invoke tools.

On macOS, Linux and Windows, the interpreter exposes no file, socket or
process API. The host gives each invocation five seconds and accepts up to
8 KiB of answer text. For an [inline chart](ai.md#visuals-in-chat),
the host validates up to 32 KiB of plain tabular text, including the
header and separators. The app draws the chart natively. Labels cannot run code,
open links or fetch content. The chart follows the local calculation's
history setting and never enters provider history automatically.
Chart output cannot be combined with signing rules or saving a file.
Kassiber instructs the model to select document output only when you ask
for a file. The host cannot verify that you asked. It validates up to
256 KiB of tabular output per invocation. Independent row
transformations can run in batches with a fresh sandbox for each invocation.
Input and output each have a 24 MiB budget accounting for text, rows, cells
and PDF layout. The host checks scope and revision between batches and
renders one CSV, XLSX or PDF only after the whole result passes validation.
Only the host chooses the name and destination. Full access and Auto with
unrestricted book sharing save directly. Other modes ask before saving.
Custom analyses persist even with chat history off. An encrypted book
stores them in SQLCipher. A plain book writes them to the reports folder
as plaintext. Official report exports still write ordinary files.

Assistant Files previews an encrypted working copy in memory. Keeping a
file leaves the original alone. Exporting writes an unencrypted copy at the
chosen location. Uploads, reattachments, analysis snapshots and rendered OCR pages
stay in process memory during use. The operating system may page memory
to disk or include it in a crash dump. This change does not erase any
temporary files left by older versions.
A PDF or image can contain sensitive material that text filters cannot detect.
Deleting a saved copy does not revoke a live upload or remove backup copies.

Signing
rules cannot be combined with document output or price lookups.
Each invocation has a 512 MiB cumulative Rust allocation
budget, including a charge for alignment and small objects. Freeing memory
does not replenish it. A caught allocation failure still invalidates the
answer. This budget does not measure total process memory.

The worker also requires the [platform sandbox](extensions.md#worker-isolation).
Linux restricts system calls with seccomp and caps address space at 768 MiB.
macOS uses a deny-by-default Seatbelt profile and CPU and file limits.
Windows uses a fresh capability-free AppContainer and a single-process job
with a 768 MiB process memory limit. The local wallet
legend and calculation can appear in saved chat provenance. They never enter
provider history automatically. No model or worker runs at startup.

Chat Markdown never loads remote images. Image references stay inert until
the user explicitly opens the link in the browser, including in restored chat
history. Right-clicking a report filename only shows a menu. Opening it or
revealing it in the file manager requires a confirmed export in the same chat
and rechecks the active book and managed reports folder. Model-authored paths
cannot open local files.

The shared viewer can also show a saved PDF after you click its confirmed
name in chat. It reads a local snapshot of at most 32 MiB through a pinned
directory chain and renders one page at a time with the isolated reader.
Each page request has a 15-second deadline. No links or scripts in the PDF
are activated. Viewing alone keeps pages local. **Add to chat** stages
the displayed snapshot locally as a regular attachment (up to 25 MiB).
Sending a question can disclose extracted text or page images according
to [chat permissions](ai.md#sharing-in-desktop-chat). Locking, masking
or changing books or conversations discards the tabs. Closing a tab
does not remove an attachment.

For an XLSX attached to chat, the desktop keeps the uploaded bytes in
memory for local preview while the attachment is active. The viewer uses
the bounded table reader below. It has no path to reveal or open externally.
A restored filename alone grants no preview access. Selecting cells and
adding a range to the draft send nothing. At send time the app resolves
the same attachment to its current file alias and includes the sheet
number and coordinates. The reference itself contains no cell contents.
The whole attachment remains subject to the chat's sharing permissions.

Saved CSV and XLSX reports use the same managed-file checks and tab
lifetime. The desktop reads tables locally, with limits on file size,
decompressed data, XML nodes, sheets, cells and text. It never evaluates
formulas, follows workbook links or extracts archives to disk. The preview
uses cached formula results when available. It rejects hidden worksheets.
For a report ZIP or an Austrian CSV folder, only CSV basenames listed in
the manifest are read and their contents must match the listed digests.
**Add to chat** stages only the selected CSV from a bundle. For an Excel
report it stages the whole workbook. [Chat permissions](ai.md#sharing-in-desktop-chat)
apply when you send the question.

Checking models for one provider, or checking one
provider in Settings, contacts only that provider; it does not refresh the
other installed CLI runtimes. A provider switched off in Settings (or with
`kassiber ai providers update <name> --disable`) is never contacted: chat,
model listing, its **Check**, the saved provider form's **Test connection**,
and the photo/PDF importer refuse it before any request. The all-runtimes
status form starts only a CLI with at least one provider row that is both
enabled and acknowledged for off-device use, so neither a switched-off CLI nor
a seeded, never-acknowledged one is started by it, even on a cold cache.
Earlier check results stay readable from the cache.

### Update checks

The app-wide consent at `<state-root>/config/update-checks.json` is owner-only
and contains only a schema version and boolean. Missing, malformed, symlinked,
or explicitly disabled consent fails closed in both the native desktop command
and packaged CLI. The renderer reads this file through the native boundary and
never restores consent from browser storage. Setup persists the choice before
creating or mutating book state. All GitHub release requests go through the
CLI's single code path — the desktop invokes its bundled CLI sidecar rather
than carrying a second HTTP client. Consent is replaced atomically, so a reader
sees either the old value or the new one and never a partial file; disabling
takes effect immediately for every scheduled check. Disabling blocks automatic
checks and plain `kassiber update`. A one-off check (`kassiber update --once`, which the desktop's
**Check for Updates…** and version line run) is its own explicit trigger: it
needs no standing consent and does not grant any, but offline mode and
`KASSIBER_DISABLE_UPDATE_CHECK` still stop it before any request.
CLI-only users manage it locally with `kassiber update --enable-checks`,
`--disable-checks`, or `--status`; the latter two never contact GitHub.

The CLI cache at `<state-root>/config/update-check.json` contains only the public
release version, URL, prerelease flag, and check time, plus the release's
public signed manifest and signature when the check verified them, and those of
the installed version if a newer release took their place; it is
written mode `0600` where supported. A sibling owner-only `.attempt` file contains only the last
automatic-attempt time so an unavailable GitHub endpoint cannot turn every CLI
invocation into another request. `KASSIBER_DISABLE_UPDATE_CHECK=1` is an
additional process-level override that suppresses automatic and explicit checks
even when persisted consent is enabled.

A newer release counts only when its release notes carry its manifest with a
signature from one of the [release signers](release-signing.md#release-signers)
built into every Kassiber build (see
[signed release notes](release-signing.md#signed-release-notes)), and the
manifest's signed version matches the tag. Someone who controls the GitHub
repository or the connection but not a release key cannot announce a fake update:
an unsigned or forged announcement is reported as unverified, never as an
update. They can still hold back news of a real one, as anyone who blocks the
request can. The maintainers use the same limit on purpose: a release with
[`[hold]` in its title](release-signing.md#holding-a-release-back) is not offered,
unless `KASSIBER_UPDATE_INCLUDE_HELD=1` is set for testing. The title is not signed,
so it can hide a release but never make one trusted. A check reads release metadata only. Opening a notification or
choosing a package never requests installer bytes.

**What’s new?** uses plain text from the same metadata response. Opening it
makes no request. The update cache omits this text. The CLI authenticates
the complete notes against the SHA-256 in the signed manifest before
extracting the excerpt. If the digest is missing or the text differs,
the app hides the excerpt and can still offer the verified package.
An authenticated critical heading shows the signed short instruction or
a local explanation of upgrade restore points. A
signed notes entry with missing or altered prose triggers a local caution.
The update check never invokes Git or fetches a tag, source JSON or notes
asset. Those are for independent verification and release operators.
Text from the notes cannot create links, load images, select a package or
change the verification result. A separate link opens the official release
page in the browser on request.

**Download & verify** authorizes one metadata refresh and one transfer of the
selected desktop package, even when automatic checks are off. The bundled CLI
requires the same signed manifest and signature as the displayed offer, a
newer version and a package for this platform. If the cache or the latest
authenticated offer differs, the transfer stops before requesting the package.
This detects withdrawals visible on GitHub at download time. A compromised
server could still replay a signed release newer than the running build.
Offline mode, `KASSIBER_DISABLE_UPDATE_CHECK` and `KASSIBER_NO_EGRESS` block
both requests.
The request uses the official release path and allows one separately authorized
HTTPS redirect to GitHub's release asset host. A broken connection can continue
once with a byte range during that same transfer (30 minutes and 1 GiB maximum).
Cancel stops it, and so does turning offline mode on. A new download always requires another click.

Kassiber stages the file in a private `Kassiber-update-*` folder under
`~/Downloads` or the home folder if Downloads is absent. Only after the
SHA-256 matches does it keep the package with its manifest and signature.
macOS quarantine and Windows Internet zone markings preserve system checks.
The result waits for a separate click. Opening an installer requires another
local verification of the same version, package, digest and signer. The app
never launches a portable AppImage. Packaged builds use the verifier at the
fixed path inside the running package for all three steps. They ignore
`KASSIBER_BIN` and `APPDIR` for these checks and refuse a missing or symlinked
verifier. This assumes the installed app and its bundled files are trusted.

For both guided and manually selected downloads, the installer handed to the OS
is a fresh copy under its signed filename in a private `Kassiber-install-*`
folder in the system temporary directory. Kassiber applies the same platform
download markings, hashes the copy and checks it again before launch.
A refusal or cancellation discards the copy. A successful handoff leaves the
copy for OS temporary-file cleanup because the installer may open after
Kassiber quits. This uses up to 1 GiB of additional space. The OS opens a
path, so this cannot protect against a compromised user account or OS.

The desktop's **Verify download** (the update dialog, Settings → Privacy, and
on macOS the app menu) runs `kassiber verify-download` on a file the user picks
or drops; it makes no request. For this platform's installer as the signed
manifest names it (`.dmg` on macOS, `.msi`/`.exe` on Windows, `.deb`/`.rpm` on
Linux), **Install** asks first, checks the file once more and hands it to the
system's default handler only if the second check found the same signed
installer of a newer release. On macOS and Windows Kassiber then quits so the
installer can replace it; on Linux it stays open, since the package manager
replaces it while it runs. Any other verified file offers only its folder.
**Check it yourself** shows the OpenSSH and SHA-256 commands for macOS,
Windows and Linux, with the release keys and the expected answers, so a user
can check a download without trusting the app.

The release workflow generates a Sparrow-style versioned SHA-256 manifest, and
`kassiber verify-download` authenticates its detached OpenSSH signature before
checking an artifact hash. Without `--public-key`/`--fingerprint` it uses the
built-in release keys; without `--manifest` it tries the signed manifests next
to the download, then the one the last update check kept. Releases published before SSH release
signing carry no signature and
remain unauthenticated. A key given with `--public-key` needs its full SHA256
fingerprint obtained independently; the built-in keys are pinned in the build. It hashes the key and pins the fingerprint, checks the SSHSIG
signature in process with the rules of `ssh-keygen -Y verify` (no external
program, shell or network lookup), and only then hashes the selected
artifact. See [release signing](release-signing.md).

Release finalization and external Linux channel publication use the same
code-reviewed list of signers from the enabled signing policy; one signature
from any of them is enough. Release
private keys never enter CI. The owner's stays in their password-manager
vault and signs only through its SSH agent with per-use approval. The owner
accepted on 2026-09-30 that this key is not offline, so a compromised vault
account or unlocked workstation could forge a release signature. A separate
protected OpenPGP archive key signs mutable APT/DNF metadata and RPMs. It
cannot produce a release-manifest signature, and the channel workflow refuses
an archive key that reuses the key material of any release signer.

On Linux, the desktop can hand a verified `.deb` or `.rpm` to the system
installer. The CLI shows the GitHub release link. Package contents cannot
prove repository provenance, so no package-manager command is offered until a
live signed origin and archive-key fingerprint are pinned and verified in
code.

The desktop and CLI use direct HTTPS for release requests. Checks use the
fixed GitHub API and refuse redirects. Both checks and downloads ignore
environment and OS proxies and per-backend `tor_proxy` settings. Opening the release
link is explicit and hands control to the default browser, including that
browser's normal GitHub cookies and privacy context.

No other Kassiber-owned path makes network calls. CLI `rates set`, `rates
latest`, `rates range`, and `rates pairs`; journal processing; metadata CRUD;
and reports are fully offline unless the user enabled their documented
report-read sync feature. Opening Review reads stored report blockers with
`ui.report.blockers.snapshot` and skips that refresh even when enabled.
If the daemon lacks this read, Review leaves readiness unknown.
The desktop daemon kind `ui.rates.latest` is a
different, explicitly live refresh operation and is rejected unless the
per-book market-rate permission is enabled.

Backend `tor_proxy` values are a deliberate per-backend routing choice. They
are honored by Electrum sockets, Esplora / Explorer-API HTTP reads (Bitcoin and
Liquid), BTCPay Greenfield HTTP sync, Bitcoin Core RPC HTTP calls, and
mempool-rate fetches that use a configured mempool backend, LND REST, and
chain-analysis acquisition. These HTTP transports ignore OS/environment proxy
discovery and refuse redirects. A selected HTTP proxy also ignores environment
`NO_PROXY` bypass rules. The pinned BDK/LWK Esplora clients cannot enforce this
policy, so those sources use the named compatibility transport
(`http_route_policy`); native Electrum observation remains available.
Partial routing is
supported: configuring a proxy on one backend does not route any other backend,
AI provider, or standalone rate provider. Proxy values may be `HOST:PORT`,
`socks5://...`, `socks5h://...`, `socks5h://USER:PASS@HOST:PORT`, or
`http://...`; encode special characters in usernames/passwords. An `https://`
proxy is rejected before connecting (`HTTPS proxy transport is not supported`)
because the HTTP CONNECT path does not establish TLS to that proxy; Kassiber
never silently downgrades it. This
restriction concerns the proxy transport, not HTTPS target nodes: their TLS
and certificate verification remain intact. Standalone
Coinbase/CoinGecko providers do not yet have a per-provider proxy setting. The
desktop setup forms detect `.onion` backend hosts and prefill the standard local
Tor SOCKS proxy (`127.0.0.1:9050`) for that backend only; Kassiber does not
start or bundle Tor, so the user still needs an existing Tor service.
Failure hints never probe an alternate Tor port.

During a requested BTCPay operation, a rate limit or a temporary gateway or
service failure can repeat the [same Greenfield GET](backends.md#btcpay-server-greenfield-api)
up to twice. Each attempt rechecks the original permission, route and time
limit. No new request is scheduled after the operation ends.

HTTP AI clients also disable ambient proxies and limit redirects to the
configured provider origin, including scheme and port. Use the configured
provider base URL for an explicit gateway. Native CLI providers and the
permission-gated GitHub update checker retain their separately documented
transport configuration.

The Rust document-provider service uses `kassiber-net` for model
discovery and OCR. Constructing the service and seeding provider configuration
contact nothing. Each invocation requires a grant bound to the document,
options, database instance and selected provider configuration. Disabled,
unacknowledged, off-device and unavailable-secret providers refuse before any
request. Only marked-local loopback HTTP(S) is admitted; no CLI provider starts.
The local-AI exception to offline mode and `KASSIBER_NO_EGRESS` applies.
Requests ignore ambient proxies and permit only same-origin redirects. Both
wire formats carry `store: false`; only the saved explicit Chat Completions
opt-out omits it. A refusal never weakens retention. No document bytes,
credentials or request contents enter the bounded RAM network ledger. Product
CLI `wallets preview-document` and interactive `wallets import-document`
grant this exact action after resolving the selected book. Imports resolve the
wallet and refuse machine, noninteractive or nonterminal input before provider
discovery or OCR. The desktop reaches the same flow through
`internal.document_import.stage` and the `ui.wallets.document_import.*` kinds
([daemon](daemon.md)).

### Isolated document readers

PDF imports, saved PDF tabs, chat PDF extraction and local evidence inspection use a separate
reader process for Poppler and Tesseract. Linux requires Bubblewrap at
`/usr/bin/bwrap` with working namespaces. Each tool runs with a private
network namespace and a minimal filesystem containing the chosen executable,
system libraries, fonts and reader data. macOS uses `/usr/bin/sandbox-exec`
with a deny-by-default profile permitting the reader and system and package
resources. On macOS the system loader can open the root directory itself
and map the dyld cache in the OS cryptex. It can read metadata under the
Homebrew `opt` directories to follow library links into the permitted Cellar.
These rules grant no recursive read access from the filesystem root.
The parent provides the document on standard input and collects
bounded output. No book or output directory is shared. If confinement fails
or the platform has no supported sandbox, extraction is unavailable.
On Linux, readers in `/usr/bin` and `/bin` take priority when those directories
are on `PATH`, so the executable can use the system libraries in the sandbox.
There is no unrestricted retry. Saved PDF tabs use Poppler's `pdfinfo` and
`pdftoppm` on macOS and Linux. On Windows or if the reader is unavailable,
choose **Open externally**. Creating reports and previewing live layouts
require neither Poppler nor Tesseract.

OCR PDF preparation launches only local Poppler `pdfinfo` and `pdftoppm`
(found on `PATH`, then in `/opt/homebrew/bin`, `/usr/local/bin` and
`/opt/local/bin`, since an app started from the Finder inherits no Homebrew
`PATH`; assistant chat PDFs look up `pdftotext` the same way),
with fixed arguments and limits: at most eight contiguous pages,
180 DPI, 2400 pixels per side, 24 MiB per PNG, 96 MiB in total and 30 seconds for
the rendering pass. Private temporary source/page directories honor the selected temporary
root; verification sets it inside each disposable data root. Child processes
are killed and reaped on timeout, and pages are removed on success or failure.
No shell or provider contact is involved in preparation; image disclosure still
requires the exact OCR action grant. PDF report/export rendering is separate.

Two document-import privacy rules are regression tested. Generic database
errors use the shared redacted diagnostic rather than raw SQLite exceptions
that may contain local paths or source values. A managed copy that fails
source-digest verification is removed after rollback rather than left as
untracked evidence; cleanup is restricted to canonical paths under the managed
evidence root. Successful accounting is unchanged.

`KASSIBER_NO_EGRESS=1` blocks the shared backend HTTP/SOCKS and Electrum
connect boundaries, native BDK/LWK observer construction, and chain-analysis
acquisition and Core Lightning client subprocesses, including loopback nodes.
Acquisition rechecks it for every
request. It is not an OS firewall and does not govern external browsers or
provider CLI processes. The update checker has its own
`KASSIBER_DISABLE_UPDATE_CHECK` override. The test-suite socket guard uses the
separate `KASSIBER_TEST_NO_EGRESS` variable and cannot intercept native-library
sockets; native transport policy therefore also needs explicit routing tests.

### Offline mode

The configuration-posture report labels only valid loopback endpoints as
`on_device`. Private LAN addresses and `.local` names can reach another machine;
they require explicit self-hosted ownership to receive that label instead of
the remote classification. Malformed endpoints remain unknown. Classification
never resolves a hostname or probes a service.

If a local privacy-report count cannot be read, it remains unknown (`null`),
with an unknown evidence label and a limitation; it cannot claim an exact zero.

**Online** in the title-bar connection panel (off means offline), **Settings →
Privacy → Work offline**, and `kassiber offline on|off|status` set one machine-wide switch,
in the manner of Sparrow Wallet's offline mode. It is stored in an owner-only
`config/offline-mode.json` under the state root. The desktop daemon and every
CLI process resolve the same path and read it before connecting. A file that
exists but is unreadable, symlinked, or of an unknown schema counts as offline.
Reading or changing the switch contacts nothing and needs no unlocked book.
Choosing **Offline** in desktop setup enables this same switch on final
confirmation. Setup waits for confirmation from the daemon before creating
books. The switch stays on even if a later step fails. Choosing a server
never turns it off.

While it is on, every boundary `KASSIBER_NO_EGRESS` covers refuses with
`network_egress_disabled`, loopback nodes included. So do the paths that
variable leaves out: remote AI providers (HTTP chat, model discovery and
connection tests, and every CLI provider broker call, status and model
listing included), GitHub update checks, and Core Lightning `lightning-cli` calls. Only an AI provider marked
local keeps working, and local providers must use a loopback URL. Offline
mode permits listing models on that server. It blocks chat and test prompts
for models tagged `:cloud` or `-cloud`, including a trailing `:latest`.
Remote and TEE providers reached through a local gateway or tunnel remain
blocked. Kassiber cannot detect forwarding under other model names.

Background refresh and authorized chain-analysis acquisition pause instead of
failing each job; an explicit source run refuses. The connection panel shows
every connection as offline and disables checks. An Electrum session that is
already open re-checks the switch before every request, so switching offline
during a sync stops it at the next request. A native BDK/LWK scan finishes the
wallet it started. The daemon handles desktop requests in order, so the
desktop switch takes effect once a sync that is running in the foreground
returns; `kassiber offline on` from a terminal applies immediately. The switch
does not govern the system browser or recall a request already sent.

`KASSIBER_NO_EGRESS` still applies on top, and the switch cannot lift it.
Because that variable covers fewer paths, the desktop keeps the switch usable
while it is set and says which connections it already blocks. `kassiber
offline` runs directly, like `kassiber update`, also in brokered mode: it is a
preference for this user account, not an access control, so any process
running as that user, an agent included, can change it.

The [Rust port's HTTPS/HTTP foundation](rust-port-egress.md#rust-gate-and-httpshttp-foundation)
adds no enabled service or request trigger. Its clients consume exact-route
consent, ignore ambient proxies, retain policy checks for proxy/TLS writes and
keep only bounded RAM metadata. They keep the explicitly local,
loopback AI offline exception and the AI/update paths outside the process
`KASSIBER_NO_EGRESS` override. Its optional offline cache requires an authoritative
cross-process revision and fails closed on missing or racing revisions; absent
that storage protocol, the preference reader stays fresh. Trust selection and
redirect behavior are documented in that reference; no failed TLS/proxy route
falls back to a different route or weaker trust.

## Offline WebAssembly extensions

The [authoring prompt](extensions.md#ask-an-agent-to-build-an-extension)
combines an embedded guide with the explicit request. It uses no files,
book reads, tool results, prior messages or provider calls. The request
itself can identify people. Review it before copying it or asking an MCP
client to send it to a coding agent. External clients have their own
disclosure and execution policies. In the Assistant, normal chat storage
and subsequent provider turns can include this exchange. Use
`kassiber ext prompt --request -` outside chat to keep it out of history
and the argument list.

The [extension host](extensions.md) runs only on explicit CLI or desktop actions.
Validation and installation execute no guest code. The interpreter supplies no
imports, WASI, filesystem, clock, credentials, subprocess or networking. There
is no startup scan, automatic update check, AI or MCP dispatch. CLI installation
stores only the module bytes in the selected directory.
Hash checks detect changes but do not authenticate publishers. A fresh
[worker process](extensions.md#worker-isolation) handles Wasm parsing,
compilation and execution. Book access, secret handling, permission checks
and writes remain in the parent. Linux x86-64 and ARM64 also require a
kernel-enforced system call allowlist. macOS requires a deny-by-default
Seatbelt profile. Windows requires a capability-free AppContainer, a
single-process job and process mitigations. Each worker gets a fresh Windows
profile. The native Windows launch receives only `SystemRoot`, `SystemDrive`,
`WINDIR`, `USERPROFILE`, `APPDATA`, `LOCALAPPDATA`, `TEMP` and `TMP` from
the parent. The guest has no environment API. The parent requests profile
deletion on cleanup. A crash or failed
deletion can leave local profile data behind. The host fails closed when
required restrictions cannot be installed. These layers reduce the impact
of interpreter bugs. They cannot establish that an extension is honest.

In **Settings → Extensions**, the native picker and drop area accept a single
local `.wasm` package. Dropping a file only requests inspection. The two
**Create with AI** copy buttons write a fixed sample request to the clipboard,
with the public SDK guide for external agents. No extension data, book content
or chat history is included. Neither button contacts a provider.
Kassiber does not endorse packages or scan them for malicious behavior.
Before any extension forms appear, the desktop separates the package's
unverified claims from the hash it computes and the access it derives from
the manifest. The user must explicitly open that selection. The decision
applies only to this import, grants no access to inputs and never carries
over to another selection, even of the same file. **Permissions and package
details** lists possible disclosures for the open package. Each action still
requires its own explicit run.
The [page protocol](daemon.md#extension-pages) accepts module and input bytes.
Each run checks the displayed hash. Read-only pages receive either no input,
the chosen file or form answers. Typed record actions also support a native
history picker and masked passphrase. The daemon alone opens the selected
history and writes an explicitly approved append. No desktop action grants
a guest arbitrary writes, wallet data or direct history access. The host renders text and controls locally.
Extension labels can still ask misleading questions. Never supply secrets
or select private key files. Neither package nor result enters the shared
desktop read cache. Leaving the screen or enabling privacy mode drops its
session. This does not guarantee erasure of every memory copy.

One approved file write can outlive that screen. The desktop keeps its
operation, original book data root, affected path and pending ticket or
completion status in RAM. The status contains no passphrase, approval,
package, file contents or guest results. If the original screen is gone,
the details are visible only in Extensions with the same data root unlocked
and sensitive values visible. The status is cleared on dismissal or app exit.
Leaving the screen cannot cancel the write or delete an exported file.

A file action receives every byte of the file the user supplies. A wallet
action receives only explicitly granted fields from one requested window.
The host requires an exact match between the action's field list and the
user's one-time grant. Wallet and legacy journal file outputs require a separate
`--allow-artifact` on every invocation. The
module can repeat or misrepresent those values in its output. Treat the results
and request hashes as sensitive. Saved previews and drafts are plaintext
outside SQLCipher. Only an explicit ordinary import adds reviewed rows to the
book. Draft IDs default to the package digest. An explicit
`--draft-source-sha256` reuses a previous source for duplicate detection.
The worker never receives this option. It grants no access to the other
package or its records. Uninstalling verifies the file digest and removes
the package alone, without starting a worker.

A [typed history](extensions.md#typed-histories) discloses only the chosen
command and one explicitly granted projection per run. All-record reports
are broader than a single key. Rows disclose order, count and action names.
Plain text can reveal private inputs and guest results can mislead. The
host renders customer invoices and sale handoffs directly from approved
records without executing a module. Exports and recovery expose plaintext.
Compatible upgrades run a synthetic probe and create an independently
pinned copy only after two decisions. No grants carry over. Old archives
and backups remain readable with their passphrase.

Typed history writes encrypt each record under a separate random key
inside the age envelope. Large groups show counts and a digest in the desktop
review. The approval covers the full set and the source revision. After a
private preview, erasing a key group
removes the decryption keys of the root and all its children from the
selected file. Encrypted bytes and their positions remain in the chain.
Old versions, snapshots, staged filesystem remnants, RAM and exports may
retain recoverable data. Erasure has no effect on separate bookkeeping
entries or copies. Keep plaintext recovery and confirmation files private.

The host flushes staged histories and exports before publication. On Unix
it also syncs the containing directory after publication. If that sync fails,
the new file may already be visible. Check it before retrying. On Windows,
the host clears the temporary attribute, flushes the file and requests a
same-volume write-through rename for both creation and replacement. It
permits replacement only after locking and checking the prior revision.
Durability depends on the filesystem and storage device honoring flushes.

A legacy [journal action](extensions.md#private-application-history) receives the
entire selected history and optional command. Only the exact installed hash
can open that history through the host. A separate descriptor supplies the
passphrase to the host. Only an explicit preview-bound apply can append
input. The host writes age ciphertext and an empty coordination file outside
the book. Use private directories and back these files and packages up
separately. A local attacker can roll back a file. Output and input files
may reveal sensitive data even when the history is encrypted. The sale
handoff omits party names and payment instructions, but dates,
amounts and repeated keys may be linkable. Nothing is sent automatically.

## Selected exports

[Smart Import](smart-import.md) reads only files and folders explicitly
chosen by the user in the native desktop or named on the CLI. Keep backups,
signing material and unrelated private data out of the selection. Inspection
is bounded and offline. It never runs OCR, calls a model, starts a sync or
attaches the file. The result uses file numbers and omits paths, file names
and raw rows. Treat the returned content digests as sensitive.

Planning uses a temporary in-memory copy of the active book. The desktop
keeps paths, wallet labels and the plan token in the import screen and
discards the selection on navigation. No path-based inbox operation is
available to chat or MCP. Confirmation scans the selection again and checks
it against the plan. The provider rows, file size and hash all come from
the same in-memory copy of each confirmed file. The writer never reopens
the source to record the run. The book stores file names, hashes and original
provider rows. A new wallet saves a path for repeat sync only for a directly
selected delimited file. A later sync can read changed content at that path.
Files discovered in folders and workbooks are one-time imports. If a folder
copy duplicates a directly selected delimited file, the latter supplies the
reviewed path, bytes and file number in either selection order. The plan
binds how each file was selected and shows whether it will save a path.
Existing wallets keep their sync settings.

On Unix, Smart Import opens each path component relative to its open parent
without following links. It lists folders through those handles and checks
that each child still has the listed inode. It checks the device and inode
of each opened component and rechecks the chain around reads. It reads
regular files through the inspected handle. Renaming a folder cannot
redirect the handle. Detected replacements block the affected entry.
These checks do not freeze files or directories during inspection.

On Windows, Smart Import checks for a local drive before opening path
components. It opens each component without following reparse points and
keeps the parent handles open during the visit. It checks the resolved
handle path and file identity before reading through that same handle.
If verification fails, the file is blocked.

## Local storage

Fresh installs use `$XDG_DATA_HOME/kassiber` on Linux (falling back to
`~/.local/share/kassiber`),
`~/Library/Application Support/at.bitcoinaustria.kassiber` on macOS, and
`%LOCALAPPDATA%\\at.bitcoinaustria.kassiber` on Windows. The paths below call
that directory `<state-root>`. On first default launch, safe same-filesystem
state under `~/.kassiber` moves there with an atomic rename when the native
target is absent. Any top-level entry except `bin` or `run` counts as state.
This startup migration never copies then deletes accounting data, merges roots, or overwrites
an existing native root; cross-filesystem, symlink-managed, and conflicting
layouts stay legacy, while `~/.kassiber/{bin,run}` stay fixed. An active legacy
desktop or operator owner defers migration; startup keeps using the legacy root
until that process stops. `kassiber status` reports the effective root.

**Moving a book.** The explicit move in [Manage books](desktop.md) creates
a fresh encrypted database under a new public catalog name. The selected
book keeps its history, tax settings, wallet data and evidence. Only files
referenced by that book are copied, with size and digest checks. Files
remain outside SQLCipher in the attachments directory. Shared servers,
credentials from backend configuration, AI settings and shared rates (including
manually entered rates) stay behind. The book keeps its Swiss KS 36 inputs,
wallet sync times and transaction prices. The copy drops wallet backend
names, local import paths and exchange sync status messages. Reconnect
servers and import files in the destination. Filed report notices move
with their reports. Saved chats, database-bound
acquisition grants, chain analysis watches (including paused watches) or
their inbox entries, unsupported source configurations (including private
Liquid blinding keys), pending reset data,
legacy ledger records or unverifiable attachments can block a move.

For an encrypted source, moving a book requires fresh confirmation even in
an unlocked session. If the source set has Touch ID enabled, the signed
macOS app can read its protected item after a biometric prompt for this
move. The daemon verifies the source passphrase as usual. A result from a
dismissed review or a different data root cannot approve another move.
The destination has its own new passphrase and inherits no Touch ID item.

The source writer stays reserved while Kassiber rechecks the reviewed
revision, reopens the encrypted copy, checks integrity and compares scoped
rows. Removal rolls back if another book’s transferred data would change.
The new directory and catalog entry are published before the source commits.
Interruption may leave two copies or a directory without a catalog entry.
Check both before retrying. Original files are removed only after commit.
This is not secure erasure. Older backups and previously exported files
are unchanged.

**Sharing.** A backup contains the current database with all its books,
the full attachments directory (including loose files), and local settings
and backend environment files if present. It may include credentials.
A single book can itself contain private wallet information, original imports,
URLs, notes and documents referring to others. For an accountant or auditor,
review and send only the required report and specific supporting evidence.

- The desktop's UI preferences (`desktop-ui.json` in the app's config
  directory `at.bitcoinaustria.kassiber`, or `KASSIBER_DESKTOP_PREFS_FILE`)
  store language, theme, privacy mode, panel layout, table sorts and window
  position in owner-only plaintext. Processes running as the same
  OS user may be able to read them. To reopen a book, schema 2 saves only a
  launch target (the launch root or a hash identifying an approved folder),
  the encryption flag and whether backend setup was custom. The hash is a
  lookup hint, never a credential. First-sync markers also use root hashes.
  Each book pin stores a hash of the data root and profile ID together.
  The list reveals the number of saved pins. It stores no book names, raw
  IDs or paths. Demo pins last only for the demo session.
  On upgrade, the desktop replaces the old identity and removes name-based
  markers on its first preferences save, even while locked. This does not
  clean old backups. Workspace and profile names, tax rules and accounting
  currency are no longer copied from the book into the preferences.
  The project catalog and approved folder paths remain separate local metadata.
  Close older desktops before upgrading. An older desktop already running
  can overwrite the new file with its in-memory settings, including cached
  book details. An older desktop started after a version 2 save treats that
  file as read-only. It can open Welcome instead of the previous book and
  lose changes to settings, including privacy choices, on restart. Use a
  version 2 desktop to keep those changes. The book database stays compatible.
  The preferences hold no notifications. On macOS the app config directory
  is the native state root, so the file sits in `~/.kassiber` until the
  default-root migration moves it. Notification
  text, detail lines, book and source scope, timestamps, and actions stay in
  RAM for the session; reading an older preferences shape drops any
  notifications it stored, and none is ever restored, so a stored Retry cannot run against
  another book. Toasts keep no history and are not forwarded to the
  operating system. The only notification preference stored there is the
  **Desktop notifications** boolean. The one-time GitHub star hint stores
  only a count of launch days, the last counted day, and whether it was shown;
  it sends nothing, and its link opens in the system browser only when the
  user presses it (see [the desktop reference](desktop.md#github-star-hint-rune-desktop)). "Ask the assistant" (an entry's More
  actions menu, shown only while AI features are on) hands the assistant the
  entry's generic title and body, each cause in plain words, and plain wallet
  names; raw server messages and hints, and any name that looks like a path,
  URL, domain, address, or port, are never part of the prompt.
- OS (desktop) notifications are opt-in under **Settings → Privacy → Desktop
  notifications** and off by default. Once on, the operating system receives
  the title "Kassiber" and one of three fixed sentences ("Background work
  needs your attention.", "Background work has finished.", or "New activity in
  Kassiber.", or their Austrian German equivalents), chosen in
  `crates/kassiber-desktop/src/native/notify.rs` from an allowlisted
  category; no other text reaches it. No
  amounts, counts, book or wallet names, addresses, txids, server names, file
  names, paths, or error text are ever included, in any privacy mode. The
  operating system may still keep them in its notification history and show
  them on the lock screen, which reveals that Kassiber is installed and was
  working; the setting says so. Kassiber itself writes nothing to disk for
  them: the delivery times used for deduplication and cooldown stay in RAM.
  Clicking one only brings Kassiber to the front; nothing is guessed from
  window focus and no entry is opened. Delivery
  only reacts to work that was already authorized and adds no network request,
  poll, or probe. On supported desktops the same opt-in allows a generic
  busy indicator in the taskbar during sync, journal processing and selected
  imports, exports and backups. It carries no progress count or book data
  and clears when Kassiber locks.
- Main-window geometry (size, position, maximized) is kept in the same
  preferences file. It holds no book, account, or path data.
- `<state-root>/config/projects.json` — global project catalog. Contains only
  project id/name/path/encrypted status/last-opened metadata. It must never
  contain passphrases, verifier hashes, wrapped keys, descriptors, xpubs,
  backend tokens, accounting rows, or chat content. Project ids/names and
  last-opened timestamps are still local metadata: choose labels accordingly.
- `<state-root>/demo/<stamp>-<hex>/` holds disposable copies of the
  [Private and Business demos](demo.md). Choosing an example or running
  `kassiber projects demo` creates a copy outside the project catalog.
  Each carries its own offline, agent-access and wallet-backend lookup files
  seeded from the user's preferences. Missing files use the application
  defaults (offline mode off, agent access off, wallet-backend lookup on).
  Creation stops if a present file is a symlink, exceeds 64 KiB or cannot
  be read safely. Neither example has a sync backend.
  Business stores refer to sample domains without credentials. Opening
  either book contacts nothing. Resetting or reopening an example carries
  its AI provider rows, key references and checks into the new copy, then
  deletes the previous generation of that example. During a desktop reset
  the active copy remains until the replacement daemon is ready. The child
  CLI receives its path in `KASSIBER_DEMO_KEEP_ROOT` and only accepts a
  recognized generation of the same example under the demo base.
  Until the desktop adopts a replacement, its empty reset marker gives
  the surviving copy priority when carrying provider settings forward.
  The desktop keeps provider edits out of the reset snapshot interval.
  The empty `.kassiber-demo-v2.lock` in the base serializes creation,
  cleanup and indexing across examples. The desktop sets
  `KASSIBER_DEMO_HANDOFF=1` for the child CLI and holds its stdin pipe
  open after receiving the result. Closing the pipe releases the lock
  when the switch succeeds, fails or is abandoned. The lock file stays
  there so older single-example CLIs
  refuse the directory before reading providers or pruning either copy.
  The keychain namespace
  is separate per example and demo directory. Business retains the legacy
  namespace. Keys stored inline carry with their provider rows.
- `<state-root>/.state-root-migration.json` — owner-only migration marker. It is
  prepared inside the legacy root and travels with the atomic rename; its
  location under the native root proves cutover completed. It contains only a
  schema version and boolean, allowing macOS to find and retire the old
  path-scoped Touch ID item; it contains no paths, file hashes, book metadata,
  or secrets.
  Kassiber writes the catalog with best-effort owner-only permissions.
- `<state-root>/projects/<project>/data/kassiber.sqlite3` — project SQLite DB.
  Contains the books/profiles in that project: descriptors, xpubs, addresses,
  transactions, metadata, rates cache, backend definitions/defaults, and any
  stored backend credentials. The same database holds edit history, custody
  reviews, journal entries and quarantines, filing records, evidence links
  and attachment metadata. Versioned BDK/LWK observer state and opaque LWK
  values live only in this database; the bindings receive no path and may not
  create a side database, wallet file, cache, or state directory. These derived
  rows are excluded from diagnostics, audit packages, and AI/desktop payloads.
- Persisted AI chat sessions also live inside that database
  (`ai_chat_sessions` / `ai_chat_messages`) — never as separate plaintext
  files. The default `auto` policy persists only when the database is
  SQLCipher-encrypted; `kassiber chats config --history off` disables it,
  `kassiber chat --incognito` skips one session, and `kassiber chats
  delete/clear` remove stored sessions. Diagnostics reports and audit
  packages do not include chat content. The opt-in `kassiber chat
  --transcript <path>` file is the one plaintext chat artifact Kassiber
  writes itself, only where the user points it. A desktop conversation stays
  in the book it started in: opening another book starts a fresh one, so an
  unsaved (Incognito or history-off) transcript, a saved chat or an attached
  file is never sent with another book's turns (see [AI](ai.md#tool-use)).
- The last explicit check of each AI provider (`ai_provider_checks`: its
  runtime status or model listing, the base URL it was made at and when) is
  kept in the same database so Settings can show it after a restart. Only a
  check the user started writes it, reading it contacts nothing, and a new
  address, key, or other real edit of the provider deletes it.
- CLI agent providers keep plaintext chat artifacts of their own, outside
  Kassiber's control: the prompts, answers, and the tool results that reached
  the provider. Codex, Claude, and OpenCode save their sessions in their own
  homes (by default `~/.codex`, `~/.claude`, and OpenCode's data directory),
  and those stay
  until the provider's own retention removes them. GitHub Copilot cannot be
  told not to save, so it writes the session into the broker's per-turn
  directory, which Kassiber deletes when the turn ends; a crash mid-turn
  leaves it behind. Incognito turns (`kassiber chat --incognito`, the
  desktop's Incognito) ask Codex for an ephemeral thread, Claude for
  `--no-session-persistence`, and OpenCode for an in-memory database, and
  fail before sending anything if the CLI cannot comply (OpenCode Incognito
  is refused on Windows); they keep their tools. OpenCode 2 also refuses
  OAuth-backed private turns: a refresh in a copied in-memory credential store
  could invalidate the original login. Key-backed private turns transfer only
  the selected integration's active credential in RAM over authenticated
  loopback APIs; the source server receives no prompt. Provider-only JSON/JSONC
  configuration is read into RAM, while user plugins, ambient MCP servers,
  project instructions, and provider-native tools are excluded. All version 2
  logs go to a null-device sink installed before launch; Windows, unaudited
  channel builds, and system-managed configuration that cannot be isolated are
  refused. Its server runs only for an explicit provider check or chat, never
  for picker display or cached restoration. OpenCode's session sharing,
  which would upload the conversation to a public link, is forced off for
  every turn whatever the user's config says. Copilot is not refused: its Incognito session still exists for the
  turn, in the per-turn directory, and the desktop and CLI say so. Selected-
  data turns run the same way and Copilot refuses them. History `off` alone
  does not reach the provider stores. Local HTTP providers such as Ollama and
  oMLX write no such store. On Linux the broker's
  per-turn directory lives under `$XDG_RUNTIME_DIR` when that is a tmpfs owned
  by the user and writable by no one else, so Copilot's session stays in RAM
  (swap aside); otherwise, and always on macOS and Windows, it lives in the
  system temporary directory, which is disk-backed. See
  [the AI reference](ai.md#agent-client-protocol-agents).
- `<state-root>/projects/<project>/config/backends.env` — project-local backend
  bootstrap file. It is plaintext. It may contain Bitcoin Core RPC credentials
  and backend tokens until `kassiber secrets migrate-credentials` lifts them
  into the encrypted project DB.
- **Find Wasabi** and choosing a wallet there read `Config.json` and `network`
  in Wasabi's data folder. The RPC login stays in memory for that request.
  Wallet files are not opened.
- Choosing Core during setup, adding a Core source, completing a missing
  local login or selecting a Core data folder automatically reads local
  `bitcoin.conf` settings and checks for cookie files in [Core data folders](backends.md).
  This works offline and reads no cookie contents. No RPC, DNS or other
  network request is made. The opaque Basic login reference
  excludes passwords. Saving re-resolves the candidate and binds the saved
  endpoint and authentication together without opening a connection.
  These reads do not run on launch or display.
- `<state-root>/projects/<project>/config/settings.json` — managed state
  manifest for the project path layout. Not secret by itself, but it reveals
  where the rest of that project lives.
- `<state-root>/projects/<project>/attachments/` — managed attachment store for
  copied local files. Transaction files use
  `<profile-id>/<attachment-id>-<sanitized-name>`. The name can reveal
  information. The database holds the relative path, size, SHA-256 digest
  and links. Reusing an attachment makes an independent copy so removal
  cannot break another transaction. URL attachments remain literal references
  in the database and are never fetched. Managed file contents are plaintext
  unless the user protects the project directory with OS or volume encryption.
- `<state-root>/projects/<project>/exports/` — generated reports and handoff
  artifacts. These are plaintext user outputs and are outside SQLCipher.
  The exception is `exports/diagnostics/*.kassiber-replay`: replay bundles
  the user exported from the desktop, always passphrase-encrypted.
- Under `<state-root>/projects/<project>/data/`, `ai-checkpoints/` normally
  holds up to five [AI restore points](#automatic-ai-restore-points) and
  `upgrade-checkpoints/` up to three [upgrade restore points](#upgrade-restore-points).
  Names, sizes, capture times, encryption mode and limited recovery metadata
  are visible without unlocking. Protect the entire project folder.
- The desktop stages chat attachments, including picked and dropped files
  and PDFs added from a tab, in memory. Up to two incomplete uploads
  and sixteen document grants are held at once. Each upload is limited to
  25 MiB. The daemon checks for 30 minutes of inactivity when staging or
  accessing documents. It releases grants on eviction, project or profile
  switch, restore, lock or exit. A preview can share its original's bytes
  until the last grant and in-flight reader release them. The next upload
  discards unfinished uploads idle for five minutes. Staging alone contacts
  no provider. Explicitly attaching evidence to a transaction still uses the
  book's managed attachment storage.
- Liquid descriptor wallets embed **private SLIP77 blinding keys** in
  `wallets.config_json`. Anyone who can read the DB can unblind your
  confidential outputs.
- Silent Payments wallets store BIP392 watch-only scan material such as
  `sp(...)` / `spscan` in `wallets.config_json`. It cannot spend, but it is
  privacy-sensitive because it can reveal matching receives to anyone who scans
  the chain with it.
- Silent Payments local scanner JSON files are not stored inside Kassiber's
  database. If you configure `silent_payment_scan_file`, protect that file with
  OS permissions and keep it out of shared or cloud-synced folders. On POSIX,
  Kassiber refuses scanner files that are not regular files owned by the current
  user or that grant any group/other permissions.
- Older installs may still resolve to `~/.kassiber`, a flat
  `~/.local/share/kassiber`, `~/.local/share/satbooks`, or a legacy
  `<data-root>/.env`; run
  `kassiber status` to see the active paths.
- Keep backend config out of version control. Prefer `COOKIEFILE` over inline
  `USERNAME` / `PASSWORD`.

### Bank statements

Imported bank statements ([bank statements](bank-statements.md)) are
personal financial data:

- Kassiber reads only files the user downloaded and never connects to a bank
  (no FinTS/HBCI, PSD2 or aggregator); importing, matching and reporting
  open no connection.
- The statement file is a managed attachment in the attachments directory,
  outside SQLCipher like every attachment; protect it as you would the
  statements. Its original file name is never stored or echoed.
- Counterparty IBANs are stored masked only; the own account is stored in
  full, like addresses. Outputs show bank free text with every IBAN in it
  masked; other account numbers inside free text are not recognized.
- Refusals name a row, column or field and never quote the file. Bank lines
  never enter diagnostics, logs or support bundles.
- The assistant sees masked IBANs, a counterparty only as a curated exchange
  name, and no remittance text or bank reference, in every tool result that
  can carry bank evidence. Accepting or rejecting a match is consent-gated.

### Upgrade restore points

Kassiber saves a local copy before a pending database migration, including
when you start from the CLI or installed through a package manager.
Creating a project, changing only the app version, checking for updates,
downloading and opening an installer do not create copies. An encrypted
project waits for a successful unlock. If capture fails, migration stops.
Check free space, permissions and other open instances before retrying.

The copy includes **all books**, managed attachments, backend configuration
and settings. It excludes exports, keychain entries, earlier points and
external originals. Encrypted projects use SQLCipher and age with the
database password from capture time. **Unencrypted projects produce
unencrypted copies.** Anyone with file access can read their books,
attachments and saved credentials. Encrypting the live database later does
not encrypt earlier copies. Remove them after verifying your replacement
backup. Deletion does not erase external backups or guarantee secure erasure.

**Settings → Data & storage** shows each copy and the total size. Preview
the replacement, then confirm it explicitly. An unencrypted copy cannot
replace an encrypted project in the desktop. Delete individual points here
to free space. The three newest migration copies rotate separately from the
five AI copies. Older copies are retired only after the migration passes
its checks. While it keeps failing, Kassiber keeps them together with the
copies from the first and the latest attempt, at most five. The extra copies
go with the next migration that passes. Until the migrated project has passed
its integrity check, every open repeats the check and refuses the project if
it fails. Local copies can retain deleted data and cannot protect against
device loss.

Capture estimates the temporary database, archive, configuration and new
attachment bytes, allows for framing and keeps a 64 MiB free-space reserve.
A point contains a `.kassiber` archive and a matching `.files` folder.
Identical attachments can share a verified private file through hard links
within or between points with compatible encryption. They never link to the
live tree. Without link support Kassiber saves a fresh copy. Each encrypted
file has a random key in the password-encrypted index. Removing one point
leaves other links intact. A shared file is freed with its last link.
The total counts shared files once, so it can be smaller than the sum of
the individual sizes. These are file lengths, excluding filesystem overhead.
Portable manual exports remain self-contained.

**Recovery when a project cannot open**

1. Quit Kassiber and preserve the original project. In the data root's
   `upgrade-checkpoints/` directory, keep the archive and its matching
   `.files` directory together under their original names.
2. Use `.files/recovery.json` to identify a candidate. This small, readable
   record gives the capture time, reason, encryption mode, all-books scope,
   attachment count, configuration flags, capture version, schema fingerprint,
   format and archive SHA-256. The recorded project version can be absent or
   reflect initialization. It cannot establish the last version used. Treat
   the record as advisory. Do not send project files or passwords to an agent.
3. Use a trusted Kassiber build that supports the point format. Replace the
   example paths below with the actual archive and a new empty project.

```sh
kassiber backup import /path/to/point.kassiber --install --target-data-root /path/to/recovered/data
```

For encrypted copies, enter the database password from capture time at the
archive prompt and again when unlocking the recovered database. A plaintext
point requires the explicit empty destination ending in `data` and no
password. With `--backup-passphrase-fd` the archive is always read as
encrypted. Import checks the archive against the metadata, the inner manifest,
the attachment index and each restored file. Plaintext checksums detect
corruption. They cannot authenticate a copy supplied by someone else.
Only use your own trusted local copies. Earlier standalone encrypted points
still import without a companion folder.

Inspect the recovered books before resuming work. Opening them in the newer
app may repeat the migration. If necessary, inspect the recovered database
with the previous compatible version. Keep the damaged original until you
verify the recovery.

### Automatic AI restore points

On an encrypted project the first approved mutating tool in a chat turn, or
each approved MCP write, takes a local project snapshot before the action.
This includes automatic approvals. A failed capture stops the write. A
failed or no-op tool can still leave a point. Reads, rejected proposals,
ordinary CLI commands and manual desktop edits do not trigger this mechanism.
Unencrypted projects get no automatic AI copy.

The writer reserves the database and makes a SQLCipher hot copy. The age
archive contains that copy, configuration and the attachment references.
Points with attachments use the same encrypted companion storage described
above. Both layers use the database passphrase from capture time.
No plaintext tar is created during capture. The archive
excludes exports, earlier points, external originals, OS keychain values
and files a chat has only staged. Automatic capture does no network I/O.
An unsupported file, a member over 4 GiB or insufficient space can block
the write. Budget space for five full copies plus a new archive and a
temporary database while saving. An active chat holds a shared lock on its
original point until the turn ends. Deletion and rotation require exclusive
access. After publication Kassiber prunes the oldest unlocked copies. If all
five points are in use, the next capture and its write stop.
An interruption or failed cleanup after durable publication can leave one
extra archive. Inventory includes its size and reports `retention_pending`.
The next capture must clear any excess before publishing another point.

The encrypted database copy and pending age archive share the reserved
`ai-checkpoints/.capture/` directory. After an interruption the next inventory
or capture removes those temporary files only after acquiring the project’s
`.capture.lock`. The empty lock file stays in place. Settings and backend
entries use the file opened for capture and the manifest reports the members
actually written. A size change during streaming aborts publication.

**Settings → Data & storage** lists sizes and lets you preview or delete a
point. It also checks for conventional plaintext migration copies and
retained restore folders by name. This is a local warning, not an exhaustive
scan. Password rotation and chat deletion leave earlier copies intact.
Incognito skips saving the conversation but a book change still creates a
point. To retire an old password, account for copies on other disks and in
OS backups too. Keep a separate encrypted backup before a long investigation.

The [desktop restore](daemon.md#desktop-backup-and-restore) replaces every
book in the project. Its private staging area can contain plaintext evidence.
Current files, including exports, move to a retained `pre-restore-*` directory.
That directory is outside the five-point limit. A restore cannot retract
information already sent to a provider, undo network requests or recall
files exported elsewhere.

### At-rest encryption — passphrase-gated SQLCipher (V4.1)

Restore installation keeps a private same-filesystem prepared tree and a
retained `pre-restore-*` copy. A bounded, owner-only `.restore-pending.json`
intent records only the container path and fixed entry names, never passwords.
Startup acquires exclusive project maintenance before recovering it, before
layout writes or database creation. An uncommitted transaction rolls back;
a committed transaction retains the restored tree and recovery copy. Invalid
or symlinked intents block opening instead of guessing. These local recovery
artifacts can include plaintext sidecars and need the same protection as the
container itself.

Each project database is optionally encrypted via SQLCipher 4, and each
encrypted project has its own passphrase. After `kassiber secrets init`, select
an explicit unlock mode for that project: `manual` prompts or uses
`--db-passphrase-fd` per process, `brokered` uses a capability-scoped in-memory
operator lease, and `unattended` opts into the separate CLI remembered-unlock
credential. Brokered mode never falls through to remembered unlock. Unlocking
one project does not unlock another.

Using **New set** in Manage books or creating another set from Welcome
creates a separate project on a normal managed launch. The set name is
visible in the local catalog and on the lock screen. Choose a neutral name.
Books added inside an open set share its database and passphrase. A launch
with an explicit data root stays in that folder during setup.

Anyone with access to an unlocked session can edit or remove a wallet
source. Deletion asks once and removes the local imported transactions.
Lock the app before leaving it unattended. Copying the stored wallet export
still requires a passphrase or the plaintext acknowledgement.

Journal processing and review apply temporarily raise the connection's page
cache to 128 MiB. This can retain more decrypted pages in RAM during the build;
the prior cache setting is restored on return, including failure. Encryption,
journal mode and durability settings do not change. See the
[journal storage contract](r4-journal-pipeline.md#3-sqlcipher-write-mode).

- `<state-root>/projects/<project>/data/kassiber.sqlite3` — when encrypted, contents are
  protected by SQLCipher 4 with stock PBKDF2-HMAC-SHA512
  (`kdf_iter = 256000`). Recoverable with the upstream `sqlcipher`
  binary using the passphrase for an ordinary encrypted set, or the
  [combined secret](#fido2-security-keys) for a set protected by a security key.
- The pre-migration plaintext file is preserved as
  `kassiber.pre-encryption.sqlite3.bak` so `mv` rolls back the change.
  Kassiber refuses to overwrite an existing rollback backup at that path.
- Legacy app-wide project migration moves old active plaintext database/config
  artifacts aside under `pre-project-migration-<timestamp>/` after the new
  project copy is staged, instead of leaving the old active paths silently live.
- `projects.json`, `config/backends.env`, `config/settings.json`,
  `attachments/`, and `exports/` are **not** inside the SQLCipher boundary.
  They are outside the encrypted database file and remain plaintext on disk.
  URLs, kinds, chain, and network metadata are not secrets and may stay in the
  dotenv. Tokens, passwords, auth headers, and basic-auth usernames must move
  into the encrypted DB — use `kassiber secrets migrate-credentials` to lift
  any pre-existing entries in `backends.env` into the encrypted `backends`
  table, or seed new credentials directly with `--token-stdin` / `--token-fd
  FD`. Until that runs, every Kassiber command warns to stderr that the dotenv
  still carries plaintext secrets.
- A wrong passphrase produces the structured `unlock_failed` envelope
  rather than a partial open. Lock contention from another process is
  `database_busy` instead, so it never feeds unlock backoff or a re-enrollment
  prompt. The daemon starts locked and refuses database work until the
  encrypted file is unlocked.
- `kassiber secrets change-passphrase` rotates the key in place via
  `PRAGMA rekey` and verifies with `cipher_integrity_check` when the
  bundled SQLCipher build supports it.
- A `.kassiber` backup file does **not** recover a forgotten passphrase.
  The DB inside the backup is encrypted under whatever project passphrase was
  active when the backup was produced.
  The archive service keeps that SQLCipher payload inside an `age` archive.
  Passphrase mode uses the locked in-process `age` crate; passphrases enter
  neither argv nor a child environment. Recipient mode searches PATH for `age`, then `rage`, and runs
  only the reference's fixed `--recipient` or `--decrypt --identity` command
  with file-backed stdin/stdout and inherited stderr/environment. This reviewed
  child starts only for an explicit backup command. There is no shell
  fallback. Staging-only import leaves the decrypted private temporary
  workspace to its caller; errors remove it. `backup import --install` and the
  desktop restore install the staged book under a maintenance lease and then
  remove the decrypted workspace.
- Kassiber has no device sync. To use a book on another device, restore an
  encrypted `.kassiber` backup there. A file-sync tool such as Syncthing can
  carry backup archives, but never file-sync a live project directory while
  any device has it open: the SQLite/SQLCipher file, its WAL, and conflict
  copies corrupt or fork.

Switching projects in the desktop daemon closes the current SQLite connection,
stops background freshness workers, clears the in-memory passphrase, and then
requires the selected project's passphrase before reads, AI tools, reports,
exports, or backups can touch that project.

#### FIDO2 security keys

**Settings → Security → Security key** adds a second factor to an already
encrypted set. Every book in the set shares it. Use one or two USB FIDO2 keys
with a PIN, ES256 and the `hmac-secret` extension. A key reset destroys access through
that credential. Save the recovery code separately from the passphrase.

Confirm your passphrase, give the key a unique name and register it. On
Linux and macOS enter the key PIN in Kassiber. On Windows choose **Security
key** in Windows Security. Touch the device each time it flashes. Disconnect
and reconnect the key for a fresh test. Write down the entire recovery code
without spaces, then enter it from your copy. Review and confirm the change
within ten minutes. The app locks and saved unlock methods are invalidated.

**Manage keys.** One set can have two keys. Each works with the passphrase.
Connect one key at a time. Choose **More options → Identify a key** if the two look alike.
Use the **…** menu to test, rename or replace a key, or remove it when a
second key is available. These names are local to Kassiber. Removing a key
does not erase its credentials for other applications.

| Goal | What you need in addition to the current passphrase |
| --- | --- |
| Add a second key | Existing key or current recovery code, then a different key. The code and the first key stay valid. |
| Replace one of two | The key you are keeping, then a different key. You can do this with both slots full. |
| Remove one of two | The key you are keeping. If a key is missing, select that key for removal. |
| Replace your only key | Current key or recovery code, then the new device. |
| Lost all keys | Recovery code and a new key. This replaces all registrations. |
| Change recovery code | Each registered key. Remove any lost key first. |
| Turn off security keys | One registered key or the recovery code, then a new passphrase of at least 12 characters. |

Replacement, removal and code changes issue a fresh recovery code. Save and
confirm it before applying the change. Review the names of the retiring,
retained and new keys. These changes rekey the live database directly,
without an intermediate passphrase-only state. Earlier copies still need
their original credentials. Keep the corresponding codes with your backup
records, separate from the passphrases. Cancelling leaves the books unchanged.
An unused credential may already have been created on the new device.
A normal passphrase change keeps the registered keys and code.

**Recovery.** The recovery code is the second factor in printable form.
Anyone with the code and passphrase can open the database without the device.
Losing the passphrase, or losing all registered keys and the code, means loss of access.
Restore a protected backup or checkpoint with its original passphrase and
recovery code. The archive password, when required, is separate. Older copies
(including migration files and checkpoints) retain exactly their earlier
protection. Restoring an older copy can reinstate retired keys and codes
or remove the key requirement entirely. When the current set or the restored
copy uses a key, the desktop requires separate confirmation of the restored
unlock requirements. Check the registrations after unlocking the restored set.

For independent SQLCipher 4 recovery the complete password is the exact
recovery code (`KSK1-` and 64 lowercase hex characters), one ASCII colon, then
the exact UTF-8 passphrase, preserving spaces and punctuation. This is the
input to SQLCipher's normal salted password KDF. The two components have an
unambiguous boundary. A copied database has no passphrase-only alternative.
Use protected input, never a command argument or log. The ordinary interactive
CLI asks for a PIN or recovery code. On Windows, type `key` to open
Windows Security or press Enter for recovery. Descriptor input uses the combined
password on the existing secret descriptor. A broker lease explicitly
authorized after unlocking still grants scoped access until it ends.
An unlocked daemon retains the combined database credential in memory just
as it retains an ordinary password. Sensitive actions in that session can
recheck the passphrase against the existing factor. Locking ends that access.
A pending device prompt does not delay session revocation. A native prompt
may take time to close. Kassiber discards its result after cancellation.
The protection does not cover an unlocked session, a compromised operating
system, plaintext sidecars or files exported separately.

**Implementation and interruption.** Only explicit requests to register or
verify a key access USB. Kassiber uses the local RP ID `db.kassiber.invalid`,
fresh challenges, user presence and verification, and signed assertions.
The 32-byte random salt, credential ID and public verification key are public
metadata in `config/settings.json`. The PIN and plaintext recovery code are never
written there. The optional `labels_v1` stores the names and dates encrypted
with XChaCha20-Poly1305 under a domain-separated SHA-256 key derived from the
high-entropy recovery factor. Anyone with the factor and settings can read
the labels. They are authenticated against the registration. Use neutral
names. Older registrations show numbered labels until renamed. No names go
into the lock screen, ordinary status, logging or AI tools.

A change stages the registration in `fido2_transition` and publishes it as
`fido2_v1` after SQLCipher verification and sync. A rotation derives fresh
key material with a new random salt. Until publication, the previous
registration is also available under `previous_v1`. After interruption,
keep both codes and the passphrase. When disabling protection, keep both
passphrases and the original code. If the passphrase attempt fails, select a registration
or use the corresponding recovery code. At the CLI prompt enter `key`
for the new registration or recovery and `previous` for the older
registration during rotation. During initial setup or disabling, Enter
tries the passphrase alone. The verified session selects the matching
registration when managing keys. With just the database file, use the
combined password above. A missing or modified settings file cannot
change what SQLCipher requires.

Adding a backup leaves the original registration and database unchanged.
Creation excludes every known registered ID, including any retiring key. A single assertion
allows both IDs with the same set salt. With two IDs the device must identify
the selected credential, and Kassiber verifies the signature with that
credential's public key. Enrollment requires this check to select the new
credential. There is no second PIN attempt to guess which key is present.
The new credential's independent 32-byte `hmac-secret` output wraps the
existing recovery code with XChaCha20-Poly1305. Associated data binds the
format, salt and both credentials. The optional `fido2_v1.backup_v1` object
holds the public backup credential, fresh 24-byte nonce and authenticated
ciphertext. Publication checks that the original registration is unchanged
under the settings lock. Keep these settings with the live database for
hardware unlock. The recovery code works without them.

Connect one USB key at a time. Use recovery on machines without compatible
hardware support. No platform needs an online account for this feature.

- **Linux** loads libfido2 ABI 1 on demand from a root-owned system location
  protected from group and other writes. The user needs hidraw access.
- **macOS** packages libfido2 inside the signed executable. No Homebrew
  runtime or relaxation of library validation is required. A plain Cargo
  development build needs a similarly protected system library or the
  [static build](rust-packaging.md#macos-arm64-needs-a-native-run).
- **Windows** requires Windows WebAuthn API 6 or later. Windows Security
  handles key verification. Kassiber sends a random challenge, its local RP,
  public credential information and a salt to the OS. The passphrase and
  recovery code stay in Kassiber. Only verified USB results are accepted.
  The assertion must match the RP, selected key, challenge and ES256 signature.
  Windows Hello and synced passkeys cannot replace the physical key. Raw
  CTAP salts preserve the same key derivation as libfido2. The system can
  require another confirmation when testing a newly registered key.

#### Native unlock credentials

**OS keychain is not the perimeter.** The SQLCipher passphrase is the
perimeter. Pick a long passphrase from a password manager and treat
the loss of that passphrase as data loss — there is no recovery path.
For passphrase-only sets, desktop macOS builds can optionally remember the database passphrase in a
desktop-only Keychain item for Touch ID unlock. Only the signed app offers it:
the item lives in the data-protection Keychain with an item-level
`biometryCurrentSet` policy, which invalidates access when enrolled fingerprints
change, and that Keychain needs the release's Keychain access group. Unsigned,
ad-hoc and development builds have no such store and offer no Touch ID; there
is no weaker app-gated copy. The CLI separately opts into its own
per-data-root item on macOS, Windows user-scope Credential Manager, or an
available unlocked Linux Secret Service. The CLI opt-in
is a non-secret boolean in managed `config/settings.json`; desktop-only Touch ID
enrollment leaves it unset. Only the native `keyring` backend for the current
platform is accepted (including a chainer only when every active child is
native); environment/config-selected third-party and file backends are rejected.
There is never a plaintext-file fallback.

`kassiber secrets status` exposes the active CLI boundary as a stable
`access_policy` code: `macos_keychain_application_acl`,
`windows_dpapi_user_scope`, `linux_secret_service_session`, or `unsupported`.
This is public-safe capability metadata, not evidence that the item is
biometric-gated.

CLI credential reads are **not biometric-gated**. On macOS the CLI item uses the
Keychain's per-binary access policy, and unsigned/ad-hoc preview binaries may
prompt again after rebuilds or identity changes. On Windows and Linux, another
process running as the same user can read the user-scoped item. This matches the
existing boundary above: a compromised process running as the user is out of
scope. Revoke only the CLI copy with `kassiber secrets forget-unlock`, revoke
only the desktop copy in Settings, or use **Saved unlock methods → Forget all**
in Settings → Lock & encryption to remove both plus the migration-only legacy item. The current credential names are
`Kassiber CLI Database Passphrase` and `Kassiber Desktop Biometric Passphrase`;
`Kassiber Database Passphrase` is legacy migration input only. Revocation does not
change the SQLCipher key or recover a lost passphrase.
If verified deletion of a CLI-owned legacy item fails, Kassiber atomically
disables CLI remembered unlock and sets the non-secret
`cli_legacy_unlock_quarantined` ownership marker. The CLI will not read or
migrate that retained value, and the desktop will not claim it. Status exposes
the quarantine so the user can remove the item manually and retry cleanup.

Desktop passphrase rotation refreshes both enrolled namespaces. A CLI rotation
cannot rewrite a biometric-protected desktop item without defeating that access
policy, so both CLI and desktop rotation arm a non-secret
`desktop_biometric_stale` guard in managed settings before SQLCipher is rekeyed.
Its value is an opaque generation token, so an older enrollment callback cannot
clear a newer rotation's guard. Because a post-rekey verification failure is
ambiguous, the guard stays armed on any rotation error and is compare-and-cleared
only after the desktop app successfully refreshes its credential, or cleared
after verified removal. The desktop therefore requires manual passphrase entry
and re-enrollment rather than attempting a known-stale biometric copy, including
after a process crash between rekey and Keychain refresh. The protected item
itself decides whether desktop Touch ID is set up (looked up without a prompt).
Earlier builds also kept login-Keychain items: an app-gated passphrase copy
(preview builds), enrollment markers, and the shared legacy item. Nothing reads
them now; saving and forgetting remove the ones this build may remove (the
legacy item only while the CLI does not own it). Login-Keychain items belong to
the build that wrote them, so another build's leftovers are refused without a
prompt (absence is checked by attributes, never by reading the secret) and stay
until deleted in Keychain Access; Forget reports a passphrase copy that stays.
The Keychain account is the data root of the book the daemon actually serves (a
book waiting on the lock screen, else the `data_root` the daemon names in its
`status`, its unlock challenge or its unlock answer; Touch ID commands wait for
that answer after a launch, a lock or a book switch, and run for no book when
nobody names one), and a Touch ID result for another book than the one now
open is discarded: a passphrase read for one book is never sent to another, and
Forget all does not clean up the CLI unlock of a book switched to meanwhile.
Managed-settings reads for this guard fail closed, and the desktop keeps the
lexical data-root for the settings path even when the Keychain account uses a canonical
path; a symlinked final `data` directory therefore cannot split the two sides of
the guard channel.

**Desktop credential stores are a separate boundary, not SQLCipher
replacement.** Desktop builds can store AI provider API keys in macOS
Keychain, Windows user-scope Credential Manager/DPAPI, or Linux Secret Service
when platform policy selects a native store. The unlocked daemon remains
trusted at runtime and receives the key only to call the configured provider.
Backend tokens, descriptors, xpubs, blinding keys, and reveal payloads stay
SQLCipher-protected and are not migrated to OS credential stores. See
[../plan/10-secret-management.md](../plan/10-secret-management.md).

**Reveal is a UX gate, not cryptographic separation.** Once the daemon
is running with the unlocked DB, it can read every credential. The
`auth_required` round-trip for `wallets reveal-descriptor` and
`backends reveal-token` enforces re-prompting for presence; it does not
add a separate cryptographic tier.

On an unlocked book, the desktop's **Details → Output descriptor** actions
can show, copy or save a public Bitcoin descriptor without another passphrase
prompt. This exposes the wallet's addresses and activity, including future
receives on a ranged descriptor. It cannot authorize spending. The desktop
requests it only on demand and builds the QR locally. The native picker
saves plain text outside the encrypted book to a new file. Keep it out of
shared folders. The viewer has no access to raw configuration, Liquid
blinding keys or Silent Payments scan material. The separate raw wallet
export still requires local authentication or the plaintext acknowledgement.

The Rust secrets continuation preserves the separate CLI remembered-unlock
namespace and authenticated database/enrollment binding. Its explicit `secrets
status`, enrollment, revocation and post-rotation refresh can access the native
credential service; startup, route mounts and ordinary display reads do not
invoke these operations. Native interop tests must launch a disposable bus and
keyring, never reuse the account's store. Backend credentials remain in the
encrypted book. Moving CLI credentials during desktop setup is opt-in.
Both that option and `secrets migrate-credentials` keep a plaintext
timestamped dotenv recovery copy, preserves non-secret and skipped lines, and
publishes sanitized bytes only after backend commits and a flushed snapshot.
Rust stages complete files before replacement and refuses a conflicting
same-name recovery copy or an observed source change during migration. These recovery
copies still require explicit user cleanup; they are not encrypted backups.

### Terminal operator broker

Brokered unlock keeps a project's passphrase only in a per-user broker process
for an explicit duration or until-lock session. It does not authenticate an
individual agent: any process intentionally running as the same logged-in OS
user can exercise the active lease's capabilities. Cross-user isolation comes
from owner-only local IPC, peer user-id/SID validation, separate native
credential namespaces, and per-project ownership locks.
Those identity/path locks are acquired before database open and inherited by
worker children, so broker death cannot release a project to a second owner
while an orphan mutation still runs. On macOS the broker spawns the signed
Touch ID helper with a broker-created inherited output pipe. The signed CLI and
broker bind to the live launcher's
verified bundle identifier, TeamIdentifier, and code-directory hash. The broker
dynamically validates the spawned helper PID against that Developer ID
requirement before writing an enrollment passphrase, closing the mutable-path
check/use gap. An inherited readiness/release gate blocks every Keychain action
until the live helper check completes. The helper accepts the request only when its parent is the
matching production-signed bundled CLI
sidecar: it validates the bundle path and signing team, then uses
Security.framework to check the live parent process against a fixed Developer
ID Application requirement for the exact sidecar signing identifier and the
helper's verified TeamIdentifier. It exposes no caller-selected endpoint or general
raw-secret return action.

Brokered mode never reads the unattended CLI remembered-unlock item. Manual,
brokered, and unattended modes are distinct and visible in `kassiber operator
status`. Normal leases may grant read, operator, and accounting-decision work;
admin operations require a fresh one-operation authorization that expires if
the operation waits in the queue for more than 60 seconds. Broker death,
logout, reboot, explicit lock, or lease expiry removes the in-memory grant.
There is no exactly-once claim across a broker crash; unproven nonzero exits
from mutating children are reported as `result_unknown`. See
[operator-broker.md](operator-broker.md) for the
protocol, platform primitives, queue semantics, and memory-zeroization limits.
On Linux the broker watches logind's per-user login state and the original
device/inode identity of the XDG runtime root, so logout or runtime-directory
replacement tears down leases even with a lingering user manager. Broker
startup fails closed when neither mechanism can prove logout lifetime; manual
mode remains available on such unusual no-PAM systems.

## Operating-system surfaces

When the window loses focus or becomes hidden, the desktop conceals
revealed setup and unlock credentials and the security key recovery code.
It closes descriptor views and cancels unpublished descriptor copies.
Switching applications still lets you paste a completed copy. When the OS
reports screen lock, sleep or a macOS user switch, the desktop also asks
to clear clipboard contents it still holds. On Linux, sleep and lock
notifications depend on systemd-logind and the session's lock reporting.
These same events drive the optional lock-on-sleep setting. Clipboard
history and copies kept by other applications are outside its control.

**Hide the window contents in the background** is off by default. When
enabled, the desktop replaces the window contents, including dialogs, with
a neutral screen while the window is unfocused or hidden. The book stays
in its current lock state. Idle and system locking still apply. Returning
restores the view only as permitted by the current lock state. A system
switcher or recorder may already have saved an earlier frame. Use
Cmd/Ctrl+L when leaving the computer.

On Windows, **Exclude Kassiber from screen capture** asks the system to
exclude the main window from compatible capture tools. It starts off.
The request uses Windows display affinity and can fail or be ignored.
It does not cover other applications or native file dialogs. Check the
shared view before displaying sensitive details. Both switches are stored
locally in the desktop preferences.

The optional system-lock setting is stored locally and applies to
encrypted books. It relies on the operating system delivering session
events. Use Cmd/Ctrl+L before leaving a machine where these events are
unavailable. External journal links require confirmation for the current
book. An interruption cancels a pending confirmation or a confirmed link
still waiting for Settings to finish.

The desktop's [wallet address browser](desktop.md) derives receive and
change addresses locally from the last successful BDK sync, including
addresses outside the scanned range. It makes no backend request. Address
pages stay in the open tab, outside the shared read cache. Closing the tab
or hiding sensitive details discards the pages and pending export.
The optional **Key exposure** column reads stored history for the selected
wallet locally. The desktop saves only the display switch
(`walletKeyExposure`, off by default). The assessment and filter stay in
the tab and disappear with it. The browser does not show keys or add any
report fields to CSV, chat or MCP.
**Export CSV** writes a plaintext file only after you
choose a new destination. Keep it private. It links up to 1,000 addresses
to one wallet and includes their observed activity and local balances.

The [Assistant](ai.md#agent-access) and [external agents](mcp.md) can
separately request up to 20 addresses per call with full agent access.
Each result links those addresses, their observed activity and balances to
the same wallet. Approval and Auto ask you to confirm each range. In Auto
the named provider receives the projected result after that confirmation.
Full access can share it directly with the provider, including a remote one.
MCP requires the workspace and
profile IDs and relies on the host's approval under the selected grant.
The address tool rejects labels because another book can inherit them.
Use a pinned desktop agent session or specify both IDs explicitly.
An ordinary terminal lease can follow book switches and its default
selection cannot authorize an address range.
A host may automate calls and combine ranges within that book.
Restricted providers and restricted MCP sessions cannot use this tool.

The same gates cover two reads of saved
[signature checks](daemon.md#signature-checks): one per payment and one per
wallet. They disclose the names the user gave the wallet's keys, which often
are people's names, how many keys must sign and which of them signed the
checked payments. Key fingerprints, the wallet policy and the IDs of signed
versions stay in the desktop. Agents cannot check a payment or name a key.
To review a range before sharing, select Approval or Auto, including
when using a loopback provider. Hiding the desktop tab does not change agent
permissions. Neither path grants access to the CSV file,
descriptors or wallet configuration.

The desktop app hands some data to the operating system. These rules keep book
data from spreading through those channels. None of them make a network
request; all are local system calls, and tooling runs (tests, headless scenes,
scripted runs) record what they would do instead of doing it.
A live window opened with the Rune inspector alone still runs the macOS
screen-share detector. To follow the desktop's Time Machine setting, start
the inspector with `KASSIBER_DESKTOP_PREFS_FILE` set to the absolute path of
the same saved preferences file the regular desktop uses. Upgrade the
inspector together with the desktop. A version 1 inspector cannot read the
Time Machine choice in a version 2 file. Updating it later cannot recall
backup copies already made in the meantime. The inspector
cannot discover another launch's override. It reads the setting when a book
opens or changes and once a minute while open, even when exclusions are off.
Without an explicit file and a readable saved choice it leaves existing marks
alone and warns in Settings → Data. New files can then be backed up, including
recreated SQLite sidecars. The inspector cannot change the setting. Its
clipboard and other desktop preferences stay isolated. Use a disposable book
for inspection, since an inspector can read the window's contents.

The app itself has no network code; every request goes through its daemon.
`crates/net/tests/chokepoint.rs` scans `crates/kassiber-desktop` like any other
crate: each program it starts (the bundled `kassiber`, and fixed local tools
such as `open`, `osascript` or `codesign`) is a reviewed entry, its one socket
is the macOS single-instance handoff (a `0600` Unix socket in the user's
private `$TMPDIR`), and Rune, pinned to one full commit, is the only git
source the scan admits. Kassiber clears Rune's ambient inspector settings at startup.
Only an explicit `--inspect-socket` argument in a tooling build starts the inspector.
Interaction timing also requires a tooling build and an explicit `RUNE_PERF=1`.
An inherited `OTEL_EXPORTER_OTLP_ENDPOINT` alone cannot start loopback requests.

- **Public Bitcoin import.** Only an explicit check, file choice or drop
  sends an export to the scoped desktop reader. The daemon accepts local
  regular files up to 8 MiB. A one-shot sandboxed child receives the bytes
  and network through stdin, with no book handle, filename or inherited
  environment. It limits text to 1 MiB and QR images to 4096 × 4096 pixels.
  Captured QR frames (BBQR, BC-UR) are decoded in the same child, up to 1295
  frames and 64 KiB. The scanner decodes camera frames in memory, keeps no
  picture, and stops the camera with the last frame or when the dialog closes.
  The parent enforces a five-second timeout, revalidates at most 16 public
  policies in a 64 KiB reply and derives addresses locally. Neither this read
  nor the device catalog contacts a wallet, USB device or provider. **Find USB devices** and
  **Read from device** are separate local actions: the first lists USB
  devices and serial ports once and asks a single Ledger whether its Bitcoin app is open, the
  second requests the master fingerprint and one public account key from the
  chosen device. Neither polls, signs or opens a network connection. The app
  contains no request to unlock a Jade, whose PIN server would need one. The
  review is sensitive and unavailable to AI and MCP. Saving uses the reviewed
  policy without reopening the file. Sync requires a separate opt-in.
- **Clipboard.** Every copy (addresses, transaction ids, `txid:vout`, payment
  hashes, amounts, labels, CSV, revealed wallet material, diagnostics) goes
  through one helper. On macOS Kassiber writes the pasteboard itself with
  `NSPasteboardContentsCurrentHostOnly`, so Universal Clipboard / Handoff does
  not send it to other devices, and adds `org.nspasteboard.ConcealedType` and
  `org.nspasteboard.TransientType`, so clipboard managers that follow
  nspasteboard.org skip it. Kassiber prepares the text and both markers as
  one item before publishing it on the event thread. Only the cleanup timer
  runs in the background, so a pending write cannot arrive after lock.
  On Windows the copy carries
  `ExcludeClipboardContentFromMonitorProcessing`, which keeps it out of
  clipboard history and cloud clipboard. On Linux it carries
  `x-kde-passwordManagerHint=secret`, which Klipper and history tools that read
  the hint honor; other history tools may still record it. With **Clear
  clipboard after copy** (on by default) Kassiber requests clearing after
  30 seconds if the clipboard still holds its copy. On macOS a fresh random ID
  identifies the item when Kassiber records its change count. Kassiber checks
  that count again just before clearing. AppKit has no atomic conditional clear,
  so a simultaneous copy in another app during that final gap can be lost.
  A copy still held is also cleared
  when the session locks and when Kassiber quits. On Windows and Linux the
  exclusion marks only exist on the self-clearing path, so with clearing off a
  copy is held for 24 hours and then cleared if unchanged. The public output
  descriptor viewer always requests clearing after 30 seconds if unchanged,
  even with the preference off. Limitation: text
  selected with the pointer and copied with ⌘C/Ctrl+C (assistant messages,
  input fields) uses the UI toolkit's plain copy and carries none of these
  marks.
- **OS notifications.** The title is always "Kassiber" and the body one of a
  fixed set of generic sentences ("Background work has finished."). No amount,
  count, wallet or account name, label, txid, address, server, path or error
  text reaches the system's notification store, the lock screen or mirrored
  devices, whatever **Hide amounts** is set to. A test scans every body and
  fails if any other module talks to the notification service.
- **OS backups.** Time Machine may back up the encrypted database along with
  readable attachments, configuration, exports and recovery copies. With
  **Keep unencrypted books out of Time Machine** (Settings →
  Data, on by default) Kassiber sets the per-item exclusion attribute
  `com.apple.metadata:com_apple_backup_excludeItem` (what `tmutil
  addexclusion` writes; no administrator rights, no change to Time Machine
  settings). For an unencrypted book it marks the database and its `-wal`,
  `-shm` and `-journal` files, and the managed `attachments/` and `exports/`
  folders when they are inside the state root. For any book it also marks the
  plaintext `kassiber.pre-encryption.sqlite3.bak` rollback copy. Marks are
  set when the open book's status arrives or changes, and checked again every
  minute while an unencrypted book is open, because SQLite recreates its
  `-wal`/`-shm` files. Only existing items are marked. The data root itself,
  anything outside the state root, and export destinations the user picks are
  never marked. When you turn the setting off or encrypt the book, Kassiber
  only attempts to remove exclusions carrying its own marker attribute
  (`at.bitcoinaustria.kassiber.backup-excluded`). It updates the marker before
  attempting removal so a failure or interruption cannot cause it to remove
  a replacement exclusion on the next pass. If the marker itself cannot be
  read or updated, only the running app remembers that cleanup was attempted.
  Settings → Data warns when cleanup is incomplete. While the book stays
  open, Kassiber checks again every minute without removing exclusions.
  Check Time Machine before relying on backups and remove an unwanted
  exclusion manually. Once the exclusion is gone, Kassiber clears its marker.
  An excluded unencrypted book is not in any Time Machine backup; keep a copy
  with an encrypted `.kassiber` backup. Windows and Linux backup tools have no
  per-file attribute Kassiber can set; the Data page asks the user to exclude
  the folder there or encrypt the book.
- **Synced folders.** Time Machine attributes do nothing for file-sync
  services. When an unencrypted book's database sits in iCloud Drive
  (including iCloud's Desktop & Documents), `~/Library/CloudStorage`
  providers, Dropbox, OneDrive, Google Drive or a Syncthing folder, the Data
  page warns that the database leaves the device in plain text. Detection
  reads only path names and local marker files (`.stfolder`, `.dropbox`).
- **Screen sharing and recording.** With **Hide amounts while the screen is
  shared** (Settings → Privacy, on by default) a Normal privacy mode is raised
  to Hide amounts while the screen is shared or recorded and lowered again
  when that ends, unless the user changed the mode meanwhile. The saved
  preference never records the raised mode. macOS has no public capture
  signal that works without the Screen Recording permission; Kassiber asks the
  WindowServer's `CGSIsScreenWatcherPresent` (private, resolved at run time,
  no permission prompt) once a second while the setting is on. It is true for
  ScreenCaptureKit recordings and shares and for Screen Sharing sessions,
  including captures of another display. If a macOS release removes it, the
  setting reports that sharing cannot be detected. Windows and Linux report no
  capture to apps; there the setting is unavailable.

## Safe-to-record CLI output

Normal `backends ...` and `wallets ...` success output now follows a narrow
safe-to-record contract for secret-bearing config values:

- backend inspection output now uses an allowlisted safe view: raw credential
  values and unknown backend config keys are suppressed, while credential
  presence is exposed through `has_*` flags
- wallet inspection output now uses an allowlisted safe view: raw descriptor
  material, Silent Payments scan material, and unknown wallet config keys are
  suppressed, while callers should rely on state flags such as `descriptor`,
  `change_descriptor`, `descriptor_state`, and `silent_payment` instead
- backend URLs shown in output drop embedded credentials and query strings;
  malformed URLs and proxy locations display `<redacted>` so parsing failures
  cannot echo the original credential-bearing input or an invalid port.
  Unparsed values remain visible only when they fully match an ASCII bare
  host or bracketed IPv6 text with an optional numeric port of one to five digits
- one deliberate exception: the desktop-only `ui.backends.settings.list` kind
  returns the raw `certificate` value for Electrum/Esplora/Liquid Esplora/Core
  RPC backends, because Settings has to round-trip the configured CA bundle
  through the edit form instead of silently clearing it. A CA certificate is
  public material, but the value can be a local filesystem path, so this stays
  off the CLI and AI surfaces, which keep `has_certificate` presence only
- error text a server, proxy or tool sends back (an HTTP error body, a JSON
  `message`, `lightning-cli` output) shows `<redacted>` wherever it repeats a
  credential the request carried, in any spelling Kassiber sent it; see
  [credential echoes](credential-echo.md) for every integration and what to
  rotate if older output was shared

This contract is intentionally narrow. It does **not** mean every CLI surface
is safe to paste into a hosted model, issue tracker, or shared log. Addresses,
notes, file paths, backend names, and other operational metadata may still be
sensitive.

`kassiber diagnostics collect` is a separate public bug-report surface. Its
report is designed to be postable publicly: it includes version/platform data,
command shape, sanitized error context, stack module/function/line frames, DB
health, and aggregate state counts. It omits raw txids, addresses, descriptors,
xpubs, Silent Payments scan material, labels, notes, exact amounts, exact
rates, backend hostnames, local paths, raw config, raw API payloads, imported
rows, and stack locals. `--save` writes the artifact under
`exports/diagnostics/` in the active Kassiber state root.
`--diagnostics-out auto` writes the same public report when a command fails.

`kassiber journals verify` (`ui.journals.verify`, assistant tool
`ui_journals_verify`) recomputes journals in an in-memory copy of the book; it
writes nothing and performs no network I/O.

`kassiber diagnostics replay-bundle export` (desktop: Logs → Export → Replay
bundle) is the opposite trade-off and is never public: a
[replay bundle](replay-bundle.md) carries exact amounts, dates, exchange rates
and tax settings so a maintainer can reproduce a journal result without the
book. Nothing from the book is copied into it: every value is generated. Its
inputs are a projection of the journal snapshot by a hand-written schema: every
table and embedded document (`raw_json` included) has a field list, any other
field is dropped, and each named field is generated by its class: amounts,
times, integers and booleans are parsed strictly and printed again, enums come
from explicit lists, tax settings from the tax-country registry. Every
identifier, local row ids included, and every digest is replaced whole by a
keyed pseudonym (a random per-bundle key that is discarded), keeping only
strictly parsed public structure such as an allowlisted address or invoice
prefix with a valid checksum, and the relative order of whole-value
identifier pseudonyms (the engine breaks ties by id); every label, note and description by a label
pseudonym; only the residual markers the engine interprets stay. Stored and
recomputed outputs pass the same closed schema; a stored cell that does not
parse refuses the export without naming its value. The manifest is generated
the same way: its book values come from the projected inputs.
The snapshot never holds descriptors, xpubs, Silent Payments or SLIP77
material, credentials, backend names, BDK/LWK observer rows, chat content,
attachments or metadata notes. Export needs explicit confirmation and a
passphrase, and the file is always age-encrypted in memory before it is
written; there is no plaintext variant. Its manifest is
watermarked and lists what is inside, the versions and a SHA-256 per part.
Export performs no network I/O.

### Sharing a source-of-funds report

[Source-of-funds review](source-of-funds-review.md) uses local wallet
observations and exchange records. Tracing a route and saving a case make
no network requests. Even a labels-only report can link wallets through
their names, timing, amounts and the owner's explanations. Review the
disclosure preview and any attachments before sharing a PDF or ZIP.

A full report can identify which inputs and outputs of a shared transaction
belong to the owner. Hiding a parent transaction also hides its outpoints
in the round summary. A visible transaction ID still lets a reader look up
the public transaction, including other participants' activity. A saved
case retains its original disclosure choices.

The assistant's source-of-funds summary includes round amounts, dates and
classifications. It omits round IDs and outpoint lists. The separate
custody review tools can show a full-access provider the transaction IDs
needed to plan or undo an answer. See [agent access](ai.md#agent-access)
before using a remote provider.

## Caveats

- **Secrets on the command line still end up in shell history if you
  use argv forms.** `--token <value>`,
  `--auth-header <value>`, `--password <value>`, `--username <value>`,
  `--descriptor <value>`, `--change-descriptor <value>`,
  `--sp-descriptor <value>`, and `--api-key <value>` should be avoided for
  real secrets. Prefer the safe replacements:
  `--token-stdin` / `--token-fd FD` (and the matching `*-stdin` /
  `*-fd` variants for the other secret-bearing fields). Only one
  `--*-stdin` option may be active per invocation; any number of
  `--*-fd` options may coexist. The SQLCipher passphrase itself never
  has an argv form: use `--db-passphrase-fd FD` or the interactive
  prompt.
- **`--debug` is outside the safe-to-record contract.** Debug stack traces,
  exception context, and any future private logs may still include sensitive
  local state. Review before pasting into issues, screenshots, or logs. Use
  `diagnostics collect` or `--diagnostics-out auto` for public bug reports.
- **Normal machine output still carries sensitive operational metadata.**
  Success envelopes now redact secret-bearing backend and wallet config
  values, but addresses, paths, notes, and infrastructure choices can still
  be sensitive in hosted-model transcripts or shared logs.
- **Cross-wallet linkability.** Running `wallets sync` for several
  wallets in one session ties them to the same IP + timing +
  `User-Agent` at the backend. Per-wallet sync calls are not per-wallet
  privacy.
- **Proxy scope is per backend.** `backends create --tor-proxy` protects
  supported backend-backed transports, but it is not a bundled Tor daemon and
  it is not a global proxy for every future network integration. Use an
  existing Tor/SOCKS service you control, or torify the whole process for
  surfaces without a per-provider proxy setting.
- **No SPV / header verification.** Backends are trusted for transaction
  history, confirmations, and fees. A malicious backend can fabricate or
  hide transactions.
- **No rate-source cross-check.** Wrong CoinGecko rates become wrong
  cost basis becomes wrong capital-gains. For tax-grade numbers prefer
  `rates set` with values you trust.
- **Austrian tax support is partial, not complete.** Kassiber ships a reviewed
  Austrian `§ 27b EStG` handoff, computed by its own tax engine, for the
  current E 1kv / exit-tax slice. There is no `K1`/`K2` corporate-tax support;
  personal-tax output does not become a corporate declaration by selecting a
  company profile. Domestic-provider offsets, withholding, and carryforwards
  need explicit review. FinanzOnline submission remains excluded.
- **Generic tax output is not tax advice.** It is accounting software
  output built on local wallet history and available pricing, not a
  substitute for jurisdiction-specific review.
- **Backend `INSECURE=1` disables all TLS certificate and hostname
  verification.** It applies only to that Electrum or HTTPS backend and should
  be used only against a local/private endpoint you fully control — never a
  public server. For your own server with a self-signed certificate, pin it
  instead with the [certificate trust flow](backends.md#self-signed-certificates),
  which also turns `INSECURE` off for that backend.
- **A pinned certificate is trusted on first use.** Kassiber cannot tell your
  server's self-signed certificate from an impersonator's on the first fetch;
  compare the fingerprint with the server itself before confirming. After
  that, a different certificate fails with `tls_certificate_changed` and is
  never accepted or re-pinned without the same explicit confirmation.
  For a public server you do not run (some listed servers use self-signed
  certificates), compare it with a fingerprint the operator publishes, not
  with what the same connection shows. Kassiber ships the certificates of
  the listed self-signed servers it could capture, used only while the
  backend sets no certificate or `INSECURE` of its own. The server may
  present that exact certificate or a chain the default trust accepts; any
  other certificate fails as changed rather than being accepted. With verification on, an expired
  certificate is never accepted, pinned or not (`tls_certificate_expired`);
  `INSECURE=1` skips every certificate check, dates included. A pin the
  trust flow wrote accepts only that exact certificate, never another leaf
  it signed.
- **Plain HTTP to Bitcoin Core is only safe on localhost.** Kassiber
  will send RPC credentials over `http://` to whatever URL you
  configure. Tunnel remote nodes over SSH / VPN / TLS proxy.
- **BTCPay and exchange keys never go over plain HTTP to another machine.**
  BTCPay and exchange backends (including Coinos) check the route for
  setup, connection tests and syncs. They refuse a `url` that is plain
  `http://` to any host but this
  computer (a loopback address, an IPv4-mapped loopback address or
  `localhost`) or a `.onion` address, which only a `tor_proxy` reaches. A
  `tor_proxy` on another machine is refused for plain `http://` too: the
  hop to it is in the clear. The refusal (`plain_http_refused`, naming no
  host) comes before any request, so the key never leaves. Use the
  server's `https://` address; a self-hosted server on your network needs
  a certificate the system trusts or a Tor address reached through a Tor
  proxy on this computer (2026-12-07). The guard checks where the
  configured proxy runs, not what it is or where it forwards: Tor on this
  computer carries an `.onion` request over its encrypted onion circuit,
  but a local proxy you chain to a Tor proxy on another machine sends the
  request in the clear on that hop, which the guard cannot see and does
  not cover. Point `tor_proxy` at Tor on this computer.
- **Fixed, identifying `User-Agent`.** Every outbound HTTP request
  advertises `kassiber/<version>`.
- **Legacy data-root continuity.** Kassiber atomically renames safe modern
  `~/.kassiber` state to an absent same-filesystem native root on first default
  launch and still discovers older flat XDG and Satbooks databases. It never
  copies then deletes state or merges roots. Unknown top-level entries count as
  state; only `bin` and `run` are excluded and remain fixed. Unsupported or
  conflicting layouts stay legacy. `kassiber status` shows the effective path.
- **Lightning node wallet kinds.** `coreln` syncs through read-only
  Core Lightning RPC methods over local `lightning-rpc` access, which is
  not least-privilege on its own; the method allowlist keeps Kassiber
  read-only. Commando connections are refused before `lightning-cli`
  starts: it accepts a rune only in argv (`--commando=peerid:rune`), which
  every local user can read from `/proc/<pid>/cmdline`, and Kassiber never
  puts a secret there. `lnd` and `nwc` remain declared but inactive.

## AI provider configuration

The local [Bitcoin account group tools](ai.md#bitcoin-account-groups) can
show an assistant or authorized MCP client which accounts the user grouped,
their labels, IDs, network, observed balances, coin counts and freshness.
The editor returns an opaque revision, input version and a flag indicating
whether saving would upgrade the project database. This flag discloses
whether the optional table exists, even if the active book has no groups.
An MCP grant cannot authorize the first save that upgrades the project.
The editor shows the compatibility warning before that save. Approval
and Auto ask each time a chat creates, replaces or dissolves a group.
Full access can upgrade the project on first save without prompting. A standing chat grant or
a switch to Full access cannot release a pending group change.
The editor withholds descriptors, derivation paths, keys, wallet configuration
and stored identity hashes. Reading or editing a group contacts no backend.

The [tax scenario](tax-variants.md) read tool shares the active book's
policy choices or aggregate totals with the assistant or MCP caller.
A remote chat can therefore disclose amounts by tax year. The local
comparison never requests prices or syncs. The tool excludes the wallet
picker, row and lot details, saved scenarios and change history.

The desktop app and `kassiber ai` CLI surface use `POST /v1/responses` or
`POST /v1/chat/completions` against HTTP providers, per each provider's API
format (see [the AI reference](ai.md#choosing-the-format)). The default seeded
entry points at local Ollama (`http://localhost:11434/v1`); add remote providers
through Settings → Assistant or `kassiber ai providers create`. A CLI proxy
(the Rust backend only; see [CLI proxy providers](ai-cli-proxy.md)) is an
off-device provider whose model list is read only on an explicit test or
refresh, and whose chats speak each model in its family's format. OpenAI
stores Responses by default, so Kassiber explicitly sends `store: false` there,
and asks for encrypted reasoning so a tool round can carry reasoning forward
without provider storage. OpenAI also stores Chat Completions by default for
new accounts, so Chat Completions requests send `store: false` too. Kassiber
never resends a request without it because of an error: an endpoint that
refuses it fails the chat with `ai_store_refused`. Leaving it out is only the
user's explicit `omit_store_field` choice for one HTTP provider (see
[stateless requests](ai.md#stateless-requests)), shown in the provider form and
on its card, and that provider's own retention then applies to prompts and
tool results; the Responses API always sends it. Other providers' retention follows their own policy. It does not use provider-side conversation IDs; typed reasoning and
function-call Items needed for a tool round-trip are replayed only in daemon
memory. Kassiber sends no app attribution headers, such as OpenRouter's
`HTTP-Referer`, that would list its usage publicly.

- **Prompts are sensitive accounting data.** A chat about quarantined
  transactions or report prep can include wallet labels, addresses, notes,
  imported document contents, backend hostnames, and tax annotations. Any
  remote provider sees that content. The provider/model picker tags each
  configured endpoint as `local`, `remote`, or `tee` so you can see at a
  glance where a prompt goes. Even on loopback, model IDs ending in
  `:cloud` or `-cloud` use remote disclosure rules in Auto and are
  excluded from local document extraction. Other model names cannot
  establish that a local server keeps requests on this device.
- **Provider access sets an upper limit.** Providers start with
  `agent_access: full`, which allows all tools, including custody-gap,
  lineage, chain-analysis source and dataset tools. The chat's
  [permission mode](ai.md#permission-modes) determines what is shared
  automatically. With detailed sharing, the provider can receive full
  chain-analysis results, an attached file's cell values and name, images,
  and PDF text extracted on this device or page images of scans.
  A restricted provider is shown none of them. Turning a photo or PDF into
  rows (`ui_wallets_read_document`) uses only a local provider on a loopback
  address, after consent, whatever provider serves the chat. During first
  setup you can restrict any off-device provider offered there. To restrict
  the CLI proxy or another saved off-device provider, use Settings → Assistant
  or run `kassiber ai providers update <name> --agent-access restricted`.
  The same restriction applies to local providers, including in Full
  access mode. Neither mode sends descriptors, xpubs,
  wallet configuration, secrets, local paths or URLs, or offers a shell; see
  [agent access](ai.md#agent-access).
- **A chat's permission mode decides who approves its writes.** `approval`
  asks before every consented tool call. `auto` approves a narrow list of reversible
  local operations and can refresh within the book's enabled report
  refresh policy. Other network calls still ask. `full_access` authorizes
  address ranges, signers, account groups, workbook wallet additions and private
  links without approval prompts. It also authorizes wallet sync, live-rate fetches,
  maintenance refreshes and chain-analysis
  acquisition: choosing that mode for a chat is the user's consent for those
  requests in that chat, and each run is still recorded in the egress ledger.
  See [permission modes](ai.md#permission-modes).
- **Remote chat only after explicit acknowledgement.** Remote providers
  start unacknowledged unless they are created or updated with
  `--acknowledge`, or confirmed in Settings → Assistant. `ai.chat`
  refuses to send prompts to an unacknowledged off-device provider with
  `ai_remote_ack_required`.
- **AI provider API keys have a narrow desktop native-store path.** CLI
  callers should use `--api-key-stdin` / `--api-key-fd FD`; the old
  `--api-key <value>` form is a warning-on-use shim and stores
  `sqlcipher_inline`. Desktop Settings writes keys through
  `ai.providers.set_api_key` and can move a provider key with
  `ai.providers.move_api_key`; provider envelopes return only `has_api_key`
  plus `secret_ref.{store_id,state}`. No generic keyring get/list API is
  exposed to the assistant; the desktop answers the daemon's key requests
  only within the book's own namespace.
- **No encrypted-while-running claim.** Once the daemon is unlocked, it
  can read stored AI keys, backend tokens, descriptors, and blinding keys to do
  its job. This does not protect against malware, admin/root access, debugger
  memory inspection, a compromised OS, or a compromised desktop app process.
- **The desktop reaches AI only through allowlisted daemon kinds.** The app
  has no network code of its own (the network chokepoint scans it), so it
  cannot reach Ollama (or any other model API) directly — every call
  passes through the daemon. The in-app AI has no shell, raw filesystem,
  arbitrary CLI, or generic daemon-dispatch access.
- **Streaming Stop is best-effort cooperative cancel, not a billing
  guarantee.** Pressing Stop sends `ai.chat.cancel` to the local daemon and
  suppresses later streamed UI updates. The chat worker stops forwarding
  deltas once provider control returns between chunks and marks the terminal
  response `finish_reason: "cancelled"`. Remote providers may still bill for
  tokens already generated or in flight. No prompt content is exposed beyond
  what was already sent.
- **Read-only AI tools send selected local data to the selected provider.**
  When tools are enabled, the assistant may read safe daemon snapshots such as
  status, overview, filtered transactions, wallet/backend summaries, profiles,
  journals, quarantine summaries, transfer-pair summaries, cached rate metadata,
  workspace health, next-action guidance, capital-gains reports, and allowlisted
  skill references. If the selected provider is remote or TEE, those tool
  results are sent to that provider as chat context.
  Chat starts with the active book. In Approval and Auto, reading the book
  list or book-set overview requires permission for that answer. **Full
  access authorizes these reads without a prompt.** Both reads stay in
  the original workspace. Kassiber never reuses
  the native provider session after granting access. The visible
  conversation, including any figures already quoted, remains in chat
  history according to the user's history settings.
- **Failed tool calls can be read back by the same chat.**
  `ui_diagnostics_recent_failures` sends the selected provider, or an MCP
  agent, this chat's (or this MCP server's) recorded failures for the open
  book. A record holds the tool, its argument key names (never values), the
  error code and hint, and id-level details only where the failed result had
  them. A restricted provider sees a full-access-only tool's record without
  its code, hint or details. The records are in RAM, per process, and other books' and chats'
  records are never sent
  ([AI tool failures](logging.md#ai-tool-failures)).
- **AI read tools use redacted daemon surfaces.** They must not expose secrets,
  descriptors, xpub material, API keys, tokens, cookies, auth headers, exact
  backend URLs, wallet config JSON, or raw wallet files. Wallet and backend
  tools return labels, kinds, URL presence flags, credential presence flags,
  and status-style metadata only.
- **Compile-failure reasons are an allowlist, not error text.** A held row's
  `evidence.compile_failure` and an activating component plan's
  `compile_failures` (see [custody resolution](custody-resolution.md#why-a-transaction-is-quarantined))
  carry a stable `rule` code with the compiler's fixed text for that code, the
  issue code, the compared transaction's asset code, the component, gap,
  transaction, allocation, leg and payout ids as stored, checked enumerations
  (`role`, `drift_kind`, `effective_state`, `evidence_status`) and exact
  integer amounts. The stored compiler message is never copied: a message
  the rule table does not know (one that quotes an operand, say) reads as
  `rule: "unlisted"` without text. A stranded route reports one total per
  asset and unit, never the custody locations it is keyed by. Only the three compile-failure
  issue types qualify, so an event or interpreter error never reaches a
  provider this way. `compile_check_incomplete` carries only the check's
  error code and a fixed hint, and `review_operation_failed` keeps the
  domain's message under the same tool-result redaction as every other
  error.
- **The [permission mode](ai.md#permission-modes) governs changes.**
  Full access authorizes all available changes without prompting. Auto
  can authorize certain reversible local changes and ordinary in-book report
  saves with full provider access. When a call needs review,
  Kassiber shows a redacted preview and waits for `allow_once`,
  `allow_session` or `deny`. Session consent lasts for that
  chat session while the daemon runs, only for the same tool name, and never
  for once-only tools. If allowed, the tool
  result is fed back to the selected provider as chat context. Unknown tools
  still return `tool_not_allowed` and never execute. External agents use the
  same executors over MCP, within the user's grant, with the agent host's tool
  approval as the consent (see [below](#external-agents-mcp)).

## External agents (MCP)

`kassiber mcp serve` is a local stdio MCP server for agent hosts. It is off by
default: calls are refused until the user turns on External agents in Settings
→ AI or runs `kassiber mcp enable` in their own terminal, and never while the
desktop's AI features switch is off. Launch,
discovery, and listing touch nothing: no database, lock, project layout, or
socket, loopback included. What agents may do is the user's grant: `read`
(the default for preferences written before grants, and for a first CLI
enable), `operator`, or `accounting_decisions`, each classified by the
operator broker's registry; admin-class work is never exposed. The desktop
preselects `accounting_decisions` with full access for a first enable and
says what that allows; the CLI asks in the user's own terminal and refuses
non-interactive callers, so an agent cannot widen its own grant. Reads never
run the opt-in freshness sync, and at `read` they are strictly read-only and
local. Writes go through the Assistant's executors with the
agent host's tool approval as the consent, and custody decisions are recorded
in the custody AI audit as `mcp_host`. Only the tools listed in the egress
table above contact the network, and only at `operator` and above. Results
pass the AI projections and redaction twice; no descriptors, xpubs, wallet
configuration, secrets, local paths, or shell dispatch are reachable. The
server writes nothing to stderr, which hosts may persist. Its results reach
the host's model; that disclosure is the user's choice when registering the
server, and Kassiber cannot control the host's provider or whether the host
auto-approves tools. On brokered encrypted books the server never holds a
passphrase: each call runs through the operator lease, whose capability must
cover the tool, and a call never starts a broker. Unattended books open per
call with the remembered credential, like any CLI command in that mode. See
[MCP](mcp.md).

**Access to this book** (*Unlock for agents* on encrypted books, *Allow on this
book* on plaintext and Demo books) lets the desktop open a scoped agent session
in the per-user operator broker (`AF_UNIX` / Windows named pipe, never TCP or
loopback HTTP): on the user's click, the desktop daemon sends the passphrase it
already holds (for encrypted books) and a random control secret over the
broker's secret frame, pinned to the active book and External agents grant (for
plaintext and Demo books, no passphrase is sent and the broker verifies via OS
peer PID that the caller holds the live exclusive desktop ownership lock for
that open book and that the database is plaintext, failing closed on encrypted
databases or non-owner callers). The session is bound to a live desktop-owner
IPC watch connection and carries all three resolved preference-file paths plus
any `KASSIBER_NO_EGRESS` restriction. Unlike a terminal lease, it is not usable
by every process of the same OS user. It admits only MCP tool calls within that
grant and pinned `(workspace, profile)` (for both `--desktop` and legacy pinned
clients), only from `kassiber mcp serve` processes the user allowed in the
desktop (bound to the process id the OS reports, not to a name), and it ends
immediately—withholding outstanding agent results—after 15 minutes without a
call, on book/project/Demo switch, encryption, lock, quit, crash/disconnect, or
after at most 8 hours. `kassiber mcp serve --desktop` never opens SQLite
directly, never starts a broker, serves `initialize` locally without contacting
a broker or creating its runtime directory, and fails closed without an active
unique desktop session. A desktop-launched broker retires after clients,
leases, work, cleanup and the brief agent status window have ended.
If a separate terminal lease also ran commands, its cached results keep
the broker running until eviction or an explicit [operator stop](operator-broker.md).
This preserves result recovery without extending any lease.
The [desktop MCP bridge](mcp.md)
can wait briefly for a fresh pairing after revocation. This grants no
additional access and makes no new connection to check for a session.
Only the desktop holds the control secret that allows
an agent. The renderer never sees the passphrase or that secret. While the
session exists, the desktop polls the local broker to show waiting agents and
activity; without one, it contacts no broker. On plaintext books, stopping
access or closing Kassiber stops MCP access, while encrypting the book is still
required to protect the database file on disk from other local programs running
as the same OS user.

This raises the bar from "connect to a socket" to "go after the allowed
process". It is not a boundary against code running as the same user that
does that. On Linux, such code can open the allowed server's input and output
pipes through `/proc/<pid>/fd`. With `kernel.yama.ptrace_scope=0` it can also
attach to any of the user's processes and read their memory, including the
desktop holding the passphrase; `kernel.yama.ptrace_scope=1` stops attaching,
not the `/proc` pipes. macOS has no `/proc`, and its hardened runtime keeps
other processes out of the signed app's memory.

## Reporting

Do not file security-impacting issues in the public tracker. See
[SECURITY.md](../../SECURITY.md) for the private reporting channel.

## Verification data

Test recordings and goldens hold complete local accounting operands, so they
are test fixtures, not product logs, diagnostics or AI projections. Only
synthetic data is checked in or published to the test-data branch:

- The recorded product sessions, whose nightly replay was retired in
  December 2026, admitted only synthetic secrets, the literals of the
  checked-in test sources
  ([plan 22](../plan/22-python-removal.md#session-replay)).
- The custody recordings ([testing](testing.md#custody-recordings)) contain
  raw custody requests, including private component locations. Wallet
  configuration is reduced to the required network/Samourai facts, and
  private policy material never enters a request. Recordings of owner books
  stay on the machine that recorded them.
- Test examples such as `custody-load`, `custody-replay` and the wallet
  fixtures need a test feature (`test-harness`, `test-hooks`) or are
  examples outside the product binary; no product command, daemon kind or AI
  route reaches them. Their outputs stay under a disposable worktree data root
  or `target/`.

No verification path grants network consent or changes observation, ownership
or tax authority.

The chain client implements explicit HTTP, Electrum, Core,
BTCPay and local Core-detection tests through the reviewed network gate.
Its action grant binds the exact daemon kind, form arguments and book; backend
configuration and display reads grant nothing. Offline refuses these paths,
including loopback. Core credentials remain bound to the effective probe
endpoint when form configuration changes. The native Lightning backend test
(`ui.backends.lightning.test`) reuses the LND/CLN report clients below: one
explicit request grants one node snapshot for the named backend only, and only
the alias, network, block height and counts leave the client. Non-Lightning
and unregistered kinds answer without a request. The current
implementation/verification boundary is recorded in
[Rust egress paths](rust-port-egress.md#chain-client-paths-r5-partial).

The Rust Bitcoin acquisition helper also requires a separate
request-local grant bound to its exact targets, backend and book/source scope.
Configuration and descriptor discovery do not grant acquisition consent; offline
mode refuses even empty target lists, and configured proxies never retry
directly. Its test-only driver fetches observations without creating ownership,
custody, absence authority or durable wallet state. See the
[acquisition egress checkpoint](rust-port-egress.md#bitcoin-protocol-acquisition-r5-preparation-only).

The native Bitcoin BDK execution helper links only the pinned
wallet/chain/core state crates. BDK receives no transport or storage path;
Kassiber's consent-bound Electrum client fetches all observations. Private cache
snapshots and book network are bound before granting the exact action. Cached
reads remain subject to consent and offline checks; proxies never retry directly.
No product route, AI disclosure or durable write is enabled by this preparation
checkpoint. See [native execution egress](rust-port-egress.md#native-bitcoin-bdk-execution-and-compatibility-caches-r5-step-1).

The native fetch assembler captures the supported single-wallet
scope and observer epochs locally before consent. One exact-action grant is
shared across its discovery, acquisition and BDK stages; revocation reaches
each transport. Missing or foreign grants, stale scope, cancellation and
offline mode refuse before traffic. Other source shapes refuse before egress.
The guarded test driver can publish the completed fetch to a disposable book.
The CLI wallet-sync service and registered no-refresh daemon paths share this
assembler. This adds no AI projection. See the
[native fetch checkpoint](rust-shell.md#bitcoin-native-fetch-assembly-r5).

The Rust compatibility fetch adapters use the same explicit-sync tip anchors:
Esplora's `/blocks/tip/hash` and Electrum's full header subscription execute
only inside the existing consent-bound acquisition action. Optional tip failure
disables reuse and does not bypass the return-time consent/offline/cancellation
fence. The no-consent HTTP regression includes the tip-hash path, with empty
attempt and egress buffers. No new connector, background job or AI projection
is introduced. The CLI `wallets sync` now uses this service for supported
Bitcoin descriptor wallets; the three daemon sync/freshness routes use the same
adapters for admitted explicit no-refresh requests.

The wallet-sync service binds one explicit grant to the admitted
connection, book identity, profile, ordered wallet selection, network scope and
resolved backends. Constructors and revalidation perform local reads only.
Preparation rechecks observer epochs and checkpoints before traffic. Publication
rechecks cancellation, grant revocation and the fresh `kassiber-net` offline
policy at every savepoint stage, including commit. The CLI/book adapter
reads the persisted offline preference afresh; `KASSIBER_NO_EGRESS` remains
enforced by the gate. No saved backend creates a grant. The service adds no
automatic trigger or AI projection. The daemon sync/freshness requests use
their separate exact-action lifecycle and terminal-flush graph handoff described
above.

Wallets using the active default retain that selection in their grant. The
service re-resolves the current stored default before fetch and publication;
changing it cannot redirect an already authorized sync to another backend.

The native `chain-analysis acquire apply` route (CLI and
`ui.chain_analysis.acquire.apply`) is the registered Rust form of the same
explicit acquisition. It recomputes the reviewed plan and mints a request-local
`kassiber-net` grant for that backend's exact route only after the recomputed
plan equals the submitted one; planning, listing and all source-grant leaves
send nothing. Every request first checks `KASSIBER_NO_EGRESS` and the offline
switch, then the gate rechecks the route; the grant is revoked before the
local save. Redirects are refused and environment proxies are never read.
Loopback fakes prove the request sequence and that refused, stale or offline
actions send nothing. See the
[acquisition egress record](rust-port-egress.md#chain-analysis-acquisition-apply-r5).
The native daemon's background worker runs authorized recurring sources with
a narrowly scoped grant bound to the saved Bitcoin Core route, only while the
encrypted book is unlocked and offline mode is off. Each request first
revalidates the lease, revision, expiry, book, domain and source fingerprint
and durably reserves quota; revocation, lock, restore, passphrase rotation and
shutdown stop it at the next request. See the
[source runner record](rust-port-egress.md#chain-analysis-source-runner-r5).

## Native configuration privacy hygiene

The native configuration privacy hygiene read (`reports privacy-hygiene` and
`ui.reports.privacy_hygiene`) inspects only stored configuration, local counts
and the active database header. It performs no DNS lookup, socket connection,
provider launch or backend probe, including for loopback endpoints. Endpoint
posture is inferred rather than verified: only loopback endpoints
(`localhost`, `*.localhost` and loopback addresses) get the `on_device` label;
LAN addresses and `.local` names can reach other machines and do not. Counts include configured disabled
AI providers. Neither classification grants network consent. The output omits
endpoints, credentials, labels, watch-only material, raw metadata and exact
amounts. The assistant reads it through the `ui.reports.privacy_hygiene` tool.
The port record is the
[Rust privacy checkpoint](rust-shell.md#privacy-hygiene-checkpoint-r5-reports-privacy-partial).

The Lightning result report reads the book and contacts nothing. The native
LND client behind the node snapshot, the backend test and the wallet sync uses
only `kassiber-net` HTTP routes. Its caller must provide current consent for the
book, profile, connection, window and immutable backend configuration, in addition to the endpoint, proxy and TLS
trust. Construction performs local configuration/certificate reads and no
probe. The gate checks offline mode, the product no-egress switch and shared
consent revocation during transport. The shared book service rechecks scope and
configuration between resources and before publication, and revokes its
request-local grant on completion or failure. It reads fixed
1000-event/payment/invoice pages, including private-peer alias
lookups, and never follows redirects or retries directly around a proxy.
Errors omit raw node bodies. A wallet sync also reads the node wallet's
transactions (`/v1/transactions`) for the mining fees of its channels, and its
balance (`/v1/balance/blockchain`).

The native CLN client gates `lightning-cli` launch
through `kassiber-net` for local IPC; commando configurations are refused
before a request exists. Exact-action
consent covers the executable, options and backend configuration as well as
the request's scope. Missing or revoked consent, offline/unavailable policy and
`KASSIBER_NO_EGRESS` refuse before launch; policy changes and deadlines stop
and reap an in-flight child. Only fixed read-only resource methods can be
called. The child owns its transport; the parent records a redacted process
marker rather than claiming visibility into child sockets. Raw output and
command details are excluded from errors. See the
[CLN subprocess boundary](rust-port-egress.md#cln-profitability-subprocess-acquisition-r5-preparation).

## Private Bitcoin origins

[Private origins](private-origins.md) uses stored Bitcoin observations only.
The desktop requests a separate inventory when you select **Show local
outputs**. Closing the panel, leaving Mirror, refreshing the book, changing
books, locking or enabling either privacy mode discards the session.
The CLI alone accepts a local review file, up to 1 MiB. Keep that file and
the result private. The result includes wallet IDs, outpoints, exact amounts
and identity exposure categories. It omits wallet configuration, scripts,
author and evidence references. Neither the review nor the comparison is
saved to the book, sent to an assistant or exposed through MCP. The read
performs no network or provider requests.

## Native reduced PSBT privacy reads

`reports psbt-privacy --psbt …` / `--psbt-file …` and
`ui.reports.psbt_privacy` analyze the supplied proposal against a single local
book snapshot, including the shared historical observer graph and reviewed
anchor exposure. File paths are literal local UTF-8 text inputs; the daemon
accepts only PSBT text and cannot receive a path, scope or graph baseline.
Neither transport performs DNS, sockets, provider probes, signing or broadcast.
The read does not persist proposal material or alter historical evidence. Its
reduced result omits raw proposals, scripts, keys, derivations, wallet
configuration and anchor contents. A depth stop or exhausted traversal budget
marks the historical linkage estimate as bounded. The reduced PSBT report
describes the retained graph. Private origins additionally checks for gaps
in the historical observations before comparing outputs.
Exact wire and all-table comparisons run under strict no-egress in both
offline-switch states. AI dispatch and the separate chain-analysis PSBT
comparison/Payjoin/entropy routes retain their existing authority boundaries.
See the [native acceptance checkpoint](rust-shell.md#registered-psbt-privacy-reads-r5-privacy-psbt).

## Native legacy privacy hygiene

The existing `ui.privacy_hygiene.snapshot` compatibility read also runs natively.
It scores only stored transaction structure and durable local inventory, with
explicit unknown coverage and advisory findings. It neither acquires missing
prevouts nor writes graph, wallet, custody or accounting state. Public snapshots
omit scores, addresses, scripts, raw JSON, wallet configuration and exact
amounts. There is no new CLI command, AI permission or network trigger;
`reports privacy-hygiene` remains the separate configuration report. The
[legacy acceptance checkpoint](rust-shell.md#legacy-hygiene-daemon-acceptance-r5-privacy-legacy)
records complete-table, exact-wire and strict no-egress checks.

## Native Mirror derived storage

The Mirror projection helper updates only the existing
book-local derived index and source-change feed, inside the caller's transaction.
Stored wallet configuration and observations supply local evidence; they grant
no acquisition consent or accounting authority. Installation, synchronization,
expiry handling and recovery perform no DNS, socket, HTTP, RPC, loopback or
provider operation. The desktop Mirror report (`ui.reports.privacy_mirror`)
can include observed Bitcoin paths from that local index. Their raw references
stay out of the CLI report and the assistant's Mirror tool, including for
providers with full access. The desktop obtains opaque references through
`ui.chain_analysis.ai_context` before a finding-specific assistant handoff.

Native Chain Analysis graph and synchronous entropy reads now use this derived
publication boundary. Saved-case, label and dataset metadata/claim reads use
only the admitted book. Explicit scope checks, immutable-case commitments,
public dataset visibility and state-bound cursors remain enforced. These reads
do not stage sources, acquire observations, probe configured providers or grant
network permission. See the
[read checkpoint](rust-shell.md#chain-analysis-local-read-checkpoint-r5-partial).

Native PSBT and dataset-preview reads parse caller-supplied bytes in memory and
retain neither the bytes nor file paths in results or receipts. Staged grants
pin a picker-selected regular file to one book and purpose by device, inode,
size and timestamps. Every read re-checks that identity, and lock, profile
switch and restore forget the grant. Receipt workers hold no database
connection and contact no provider. See the
[completion checkpoint](rust-shell.md#chain-analysis-psbt-preview-and-receipt-completion-r5).

After-statement observation and disk-book drivers exist only in the test harness.
Their synthetic parity fixtures and SQLite/SQLCipher interruption artifacts stay
under the disposable worktree data root; they are not product disk logging or
user diagnostic exports. See the
[native durability checkpoints](rust-shell.md#mirror-durable-triggers-and-contributions-r5-partial)
for the boundary and verification evidence.

### Workbook privacy

The [reader](imports.md#workbooks-as-evidence) works locally on a staged
file. With full agent access a remote provider can see selected cells and
book matches. Links are represented by references, classes and hosts.
Recognized extended keys, descriptors, WIF keys and runs of at least twelve
English BIP39 words in text or adjoining cells are masked. This includes
phrases split across rows, columns or grids. Ordinary words can also match.
Detected wallet material also blocks ledger previews and the chat
paths for ledger imports and managed attachment copies. Checks use private
temporary snapshots and apply to the bytes consumed by those paths.

This detector cannot cover arbitrary encodings, layouts, languages, images
or unparsed workbook parts. Never attach backups, seed phrases or spending
keys. The original source and any pre-existing copies are unchanged.

A [workbook link confirmation](ai.md#keys-in-a-workbook) stores the full
selected HTTPS URL in the transaction's ordinary URL attachment, including
any query or fragment. Treat copies and backups of that book accordingly.
The model sees the reference and, where permitted, the host. No request
goes to that host. Creating a watch-only wallet from a workbook also needs
a fresh ownership confirmation and contacts no backend.
