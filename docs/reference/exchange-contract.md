# Exchange contract

Every exchange importer works the same way; only the provider's API and
export formats differ. An exchange module in
`crates/wallets/src/file_import/exchange_api/` is:

1. a **transport** for its API (signed reads with a read-only key the user
   creates in their own account) and/or a **parser** for its file exports,
   each reading the provider's rows into the shared `Event`;
2. the **table** of what each of its row types means;
3. one `Descriptor` in the registry (`exchange_api/contract/registry.rs`).

Everything else is shared and lives in `exchange_api/contract.rs`, written
once for every exchange.

## Events and the registry

An `Event` is one provider transaction: its record identity, time, kind
(`Movement(kind)` or `Trade`), what left the account (`sent`), what reached it
(`received`), its fee, the exact execution value the provider states for a
trade, an optional description and the provider's evidence (`raw_json`).

The `Descriptor` names the backend and wallet kind, the provider, which assets
the importer reads (`AllAssets` or `BitcoinOnly`), the API's default URL and
credentials (key alone or key and secret), the API's `fetch` and desktop
`probe`, and the envelope's `skipped` keys where the exchange reports them.
The CLI sync, the desktop key check and the provider wallet's label read the
registry; no caller matches on an exchange's name, except one: the sync
recognises Binance movements an earlier build stored under their txid
(`exchange_api::stored_ids`) before it stores the fetched records. Moving
that into a descriptor hook is a follow-up (TODO).

## The asset scope is a filter

`Mapper::admit` decides, from an event's assets alone and before its type is
read, whether the event is mapped:

- an event that moves Bitcoin (`BTC`, `LBTC`) is always mapped, the same way
  in every scope;
- an event that moves only fiat is counted as fiat-only and left out;
- an event without Bitcoin from a `BitcoinOnly` importer is counted per asset
  in `assets.unread` (with a `next_step` naming the provider) and left out;
- from an `AllAssets` importer it is kept in a `crypto` wallet, and counted in
  `assets.skipped` and left out in a `bitcoin` wallet.

So a row type Kassiber does not map in another coin never stops a Bitcoin
wallet's import, and turning the scope on never changes a Bitcoin row.

For a new multi-asset API connection, the desktop preview first maps the
history in `crypto` scope. On a validation error, `Mapper::map_history`
can retry that same history locally with a fresh `bitcoin` mapper.
The preview writes nothing. A sync or file import always uses the
wallet's chosen scope and propagates any mapping failure.

Bitvavo, Coinbase and Bitpanda can identify earlier bookings that no
longer represent a balance change. A sync checks those IDs in the same
write transaction as the import, including both wallets if it redirects.
Active amounts or fees stop the import with the local transaction IDs
for review. Only the owner can exclude those rows.

A trade is filtered by the assets it trades, never by a fee row in a third
asset. Where a parser books such a fee as its own `Fee` row (Kraken, the
Binance Transaction History CSV), another asset's trade that pays its fee in
BTC books only that BTC fee-only row in a `bitcoin` wallet, the same row the
`crypto` scope books next to the trade; a BTC trade's fee in a coin the scope
does not keep is counted, not refused.

`Mapper::admit_classed` takes the provider's own class for each asset
(Bitpanda's stocks and metals are `Excluded`): an excluded asset is counted in
`assets.excluded` and never kept; traded against a kept crypto asset, the
exchange refuses the event, because that crypto leg is a disposal.

`Mapper::push` turns each admitted event into its record through the shared
record builder: a `Movement` as its kind, a `Trade` as a buy or sell, a
`Swap(reference)` leg as a `swap` row (priced only where the provider states
each leg's fiat value) carrying `swap_ref` (the import
pairs both legs), and a `Fee` in a third asset as a fee-only `fee` row. A
sync's envelope always carries `assets` and `swap_pairs`, and `skipped` where
the exchange reports it.

### After a tax tool

Direct exchange file imports and syncs compare new rows with those a CoinTracking or Blockpit wallet
counts, by Smart Import's [rule and code](smart-import.md#tax-tools) and in one
place for every exchange. A row that may be one of the tool's within 26 hours is
stored for review: excluded, in the review queue and tagged with the tool that
has it (`held_for_review`). A conflicting amount for the same asset and
direction at the same instant on a named exchange also waits. Including that
row leaves the other amount counted. If a matching pass exceeds 400,000
candidate pairs or same-instant conflicts, the sync fails with
`import_comparison_limit` before storing any of its transactions. A missing
transaction counts even within the period the tool exported. Each tool row
matches at most one incoming row. A unique withdrawal at the same exchange
and instant with identical principal and stated fee stays out even if one
source includes the fee in the amount. Such withdrawals and both legs of a
swap the tool has count towards `in_tax_tool`. A swap it only may have is left out and
counted (`unclear_swaps`). A direct file reports matches as
`already_in_book` across sources and includes them in its skipped count.
Its coverage still describes the full file. Provider corrections within
the destination wallet keep their existing changed-row review.

A row the wallet already has is never touched, so an answer stands. Rows the
tool files under another exchange are not compared. An account name Kassiber
does not know may be this exchange, so its rows are, but it covers no time. The
tool's wallet stops reading its saved file once the sync brings new rows.
Without a tax tool's wallet in the book the step reads nothing but that.

## Payment hash

An event may name the Lightning payment it settled (`Event::payment_hash`:
64 lowercase hex digits, and the network of the invoice it was read from,
if any). The mapper stores it in the record's typed `payment_hash` with the
`importer` source Strike's importer writes, so custody can link the row to
the other side's Lightning row
([exchange Lightning payments](custody-resolution.md#exchange-lightning-payments));
the text label alone is not authority, custody also needs the row's
provenance (today only the Coinos sync's, `coinos_api`). The sync marks
each such row with the reserved raw key `_kassiber_payment_hash_by`
(`<kind>_api`), which the import strips from every input, so the loader can
tell the sync's hash from one another input filled. The sync refuses,
naming the payment, a hash whose invoice names another network than the
book's (mainnet in a book without a network binding), inside the same
write as the rows; a file export that sets an invoice network is refused
until it checks one too. A row an earlier sync stored without a hash takes
it on the next sync. Only Coinos sets one today
([Coinos](coinos.md#lightning-payment-hashes)).

## Balances

An exchange that states its own BTC balance returns it from `fetch` as a
`Balance` (whole msat or why it is unknown, `as_of`, and which balance it is).
The envelope then carries `provider_balance` (the figure against the wallet's
book balance after the import: `matches`, `mismatch` or `unavailable`) and,
when the figure is known, `reported_balance` (`{asset, amount_msat, as_of,
scope}`). A mismatch is reported, never corrected. A known figure is also
stored as an `api` [balance checkpoint](balance-checkpoints.md#exchange-syncs)
in the same write as the rows (the envelope adds `balance_checkpoint_id`); an
unknown one stores nothing, and a checkpoint that cannot be stored never fails
the sync.

## File exports

[Smart Import](smart-import.md) passes screened CSV contents directly into
the registered reader. The dedicated import can also supply a file path
for formats such as Bitfinex archives. Both paths use the same event mapper
and compare voided payments with the wallet.

[Standalone histories](../exchanges/history.md) use the inbox and a named
file wallet. Their `history_*` formats retain normalized transaction evidence
and separate identities per leg. They have no API account binding or saved
sync path. The table overlap check also compares them with later API syncs.

An exchange's file exports are `FileFormat`s in its `Descriptor`: the import
format, which assets the parser reads (an export may hold every asset where
the API reads only BTC, as Binance's Transaction History does) and the
parser, which hands its events to the same `Mapper`. A file import reads the
wallet's scope and label like a sync. Where the API and an export give one
transaction different identities (`shared_ids: false`; Binance's export has
no ids, and Bitpanda's are not known to match the API's), a wallet takes one
source only: an export is refused in a wallet with a backend, and a sync in a wallet that holds `<kind>:csv:` rows.

## Stored identities

Each exchange builds its events' identities itself, exactly as books already
store them (`kraken:<ledger id>`, `coinbase:<transaction id>`, Binance's BTC
transfer movement `id` since 2026-12-01, `bitpanda:<transaction id>`); the
contract never rewrites one. An exchange whose earlier builds keyed rows
otherwise names a `stored_ids` step that gives a sync's record the id the
wallet already stores it under (Coinbase movements earlier builds keyed by
their chain hash), so a re-sync matches the stored row instead of storing it
twice. Binance rows an earlier build stored under their `txId` keep that
identity: a sync matches them by the movement `id` in their raw row, or,
stored without one, by amount when exactly one row could be the movement,
and refuses when several could
([imports](imports.md#binance-api-and-supplemental-csv)). Kraken, Coinbase
and Binance keep the Python reference's reading of their BTC rows, pinned by
`crates/wallets/tests/vectors/python_exchange_api.json`; a vector whose
output changes on purpose is listed in `python_exchange_api_departures.json`.
Binance dividend `divTime` and its `time` fallback are milliseconds. As in
the supplemental CSV importer, a conversion before 3 January 2009 fails
validation. This catches seconds that would otherwise post in 1970.
