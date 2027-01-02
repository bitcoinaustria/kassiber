# Book network scope

A book is a profile inside a local project database. Settings → Bitcoin binds
that book to one environment: main, test (testnet3), testnet4, public signet,
or a named regtest instance. Bitcoin and Lightning share the Bitcoin domain;
Liquid has its own compatible domain. Signet and testnet4 do not imply a Liquid
network. The binding is immutable. Switching active books changes scope; it never relabels saved data.

Existing books start unbound. Local historical inspection remains available.
Accounting and report preparation reject mixed or contradictory histories.
External chain-analysis acquisition requires an explicit binding. The one
exception is following a single payment on an owner's press: on a public network
the payment names its network and the server has to prove the same genesis, so
an unbound book can use it. Regtest always needs the binding. A binding
neither authorizes network requests nor converts declared scope into ownership,
confirmed transactions, native observer evidence, or tax evidence.

## Review and bind

Bitcoin wallet imports and new Bitcoin connections default to mainnet.
Settings → Bitcoin shows **Mainnet (default)** until a network is chosen.
A single other network in the book's inventory appears as detected. Mixed
or conflicting histories require review. The default does not bind the book
or override an explicit network on a backend or a CLI command.
Picking a network runs the local preview and asks for confirmation before
the permanent binding. Recorded
connection networks and the history split are under **Advanced**.

`networks inventory` reads wallet metadata, transactions, scoped acquired
observations and native observer/policy/output inventories. `networks plan`
previews a binding; `networks bind --plan-id …` recomputes the same recipe against
a consistent database snapshot. Any intervening source change invalidates the
preview. Unknown wallet scope requires an explicit `--declare-wallet ID`; the desktop
offers one switch that declares every connection without source evidence.
Contradictory or mixed histories cannot be overridden by a declaration.

For regtest, `--chain-instance-id UUID` identifies the user's particular local
chain history. Genesis and the word `regtest` cannot identify an instance.
After a reset, use a new instance and book; never reuse an old identity to
reinterpret historical transactions. Custom signet challenges are not configured
by this interface; the signet choice denotes the standard public network.

## Testnet3 and testnet4

`test` is testnet3, and so is its alias `testnet`; existing `test` books,
wallets and backends keep that meaning. `testnet4` is a separate environment
(`networks plan|bind --environment testnet4`): it has its own genesis block,
so a testnet4 Electrum server cannot sync a testnet3 wallet, and a binding,
wallet, backend or observation of one is refused in a book of the other
(`book_network_mismatch`). Liquid has no testnet4 counterpart: a Liquid row or
wallet claiming testnet4 is contradictory evidence.

Both testnets, and signet, share the same address and key prefixes (`tb1`,
`m`/`n`, `2`, `tpub`). Kassiber never infers which testnet a prefix belongs
to: an address named by an import is valid in each test network and only the
book's binding decides. BTCPay labels every `tb1` server `test` and exposes
nothing that tells the three apart, so it imports no balance from such a
store (a wallet source or payment ledger is refused with
`btcpay_network_ambiguous`; invoices as provenance and mapping onto a tracked
wallet stay available). Local Bitcoin Core detection offers `test` from the
`[test]` section, port 18332 and `testnet3/.cookie`, and `testnet4` from
`[testnet4]`, port 48332 and `testnet4/.cookie`, and lists a candidate only
when its node reports that same chain. A Core sync refuses a node whose
`getblockchaininfo` chain is not the wallet's network
(`backend_network_mismatch`) before it imports anything, reading the call the
import already made. Native Electrum sync checks the server's genesis block.
Every mainnet sync also refuses a backend on the other side of the
[2026 chain split](backends.md#the-2026-chain-split) (`backend_chain_split`).
Esplora and the compatibility Electrum route still trust the backend's saved
network, as they always did for signet and testnet3. The desktop offers `mempool.space:40002` as the testnet4
public Electrum server and `mempool.space/testnet4` for explorer links.

Chain-analysis reads and acquisition (`chain-analysis … --network`, the
assistant's graph tools, attribution manifests) do not take `testnet4` yet;
they refuse it like any other unsupported network. The desktop's PSBT
inspection keeps a testnet4 book's binding and says it is unavailable rather
than analyzing under mainnet.

The first testnet4 binding of a project rebuilds its bindings table with an
environment list that allows `testnet4`, copying the existing bindings
unchanged. Older Kassiber builds refuse such a project; see
[database compatibility](database-compatibility.md#testnet4-network-bindings).

Wallet creation, updates, import batches, sync preflight/publication, journal
construction and report preparation share the same policy. Reviewed unknown connections use the book's routing default without
rewriting their historical config. Parallel sync results pin the environment
identity and cannot publish after a new binding. Explicit backend instance
assignments must match. Publicly shared graph caches need explicit matching
instance provenance before a regtest book can reuse them.

Some importers store a provider `network` field that names a payment rail, not
an environment. The check reads three of them by source: Bull Bitcoin wallet
CSV `bitcoin`/`liquid`/`lightning` and Coinbase's `network` object are no
evidence, and Binance's `"BTC"`, `"SEGWITBTC"` and `"LIGHTNING"` rails on a
BTC row are mainnet evidence (another Binance rail is a token network the
importer leaves out). Any
other unknown value contradicts the row's network. See [imports](imports.md#binance-api-and-supplemental-csv).

Bindings are authored immutable scope. Backend credentials and observer
ownership authority remain local.

## Split mixed history without changing the original

Settings → Bitcoin → Advanced → Split history into a separate book, or `networks
split-plan` and `networks split`, produces a separate encrypted project backup.
Choose the target environment and connections, review the computed partition,
then choose the backup destination and encryption passphrase (CLI also accepts
an age recipient).
The source project is never moved, pruned, or rewritten.

A book that still holds archived general-ledger rows from an earlier version
cannot be partitioned; those rows cannot be split by connection. The plan
reports `legacy_ledger_present` and export fails with
`book_network_review_required`. Back up the project, then remove the archived
data with `kassiber maintenance purge-legacy-ledger --confirm` if it is no
longer needed.

Shared transaction answers refer to Bitcoin outpoints across wallets.
The split refuses a book with any answer history, including revisions
that were later undone. Keep the book together or split a backup made
before the first answer.

The plan binds the book's tax calendar and maximum cached rate age to the
same source snapshot as its rows. A change to either setting requires a new
preview. Export copies both settings from the approved snapshot.

The partition retains original immutable row IDs. Authored relationships must be
closed within the selected connections: a custody component or other linked
record crossing the boundary blocks export. Import batches travel with the rows
they created, with their stored import sequence, so a held duplicate import stays
held and a confirmation stays bound to its group; a batch whose rows span the
boundary blocks export. Attachments are
checked against their stored hashes. The target excludes unrelated profiles, backend and AI secrets,
derived journals, observer SDK caches and previously saved/filed reports. Native
observation provenance and selected wallet policy history remain evidence, not a
freshness claim. Source reports remain in the original project.

Restore the `.kassiber` file through the existing backup import flow into a new
project. It receives a fresh database identity and the reviewed immutable binding.
Reconnect its selected sources and rebuild journals before generating new reports.
Encrypted source projects retain inner database encryption as well as the outer
backup encryption. Export cannot overwrite an existing destination.

## Shared service

`core/book_network.py` owns inventory, preview/apply and the constant-size
`require_chain_domain` lookup. `ui.networks.binding` is the lightweight active-book
scope query. `ui.networks.inventory`, `.plan`, `.bind`, `.partition_plan` and
`.partition_export` power the desktop; the `networks` CLI uses those same services.
`core/book_network_migration.py` owns partition closure and the standard backup
artifact. Local analysis readers use `observation_matches_binding` before combining
physical observations from different stores.
