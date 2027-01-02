# Bitpanda

Kassiber reads Bitpanda history through Bitpanda's public REST API, read-only,
or from its [transaction history CSV](#csv-export).
This page records the API as documented, how each event maps to Kassiber
records, what is skipped or refused and why, and how to set up a key. The
importer is `crates/wallets/src/file_import/exchange_api/bitpanda.rs`, on the
shared [exchange API framework](rust-exchange-sync.md). The Python backend
never had a Bitpanda importer.

## Sources

Checked against the [Bitpanda developer documentation](https://docs.public.bitpanda.com/)
on 2026-12-20.

| Page | URL |
| --- | --- |
| Overview | <https://docs.public.bitpanda.com/overview> |
| API key generation (scopes) | <https://docs.public.bitpanda.com/api-key-generation> |
| Migrating from the legacy API | <https://docs.public.bitpanda.com/migrating-from-the-legacy-api> |
| API and MCP rate limits | <https://docs.public.bitpanda.com/api-and-mcp-rate-limits> |
| List operations (`GET /v1/operations`) | <https://docs.public.bitpanda.com/list-operations-4375770e0> |
| Operation schema | <https://docs.public.bitpanda.com/operationresponse-877253d0> |
| List assets (`GET /v1/assets`) | <https://docs.public.bitpanda.com/list-available-assets-4375772e0> |
| List currencies (`GET /v1/currencies`) | <https://docs.public.bitpanda.com/list-available-currencies-4375771e0> |
| Current key (`GET /v1/api-keys/current`) | <https://docs.public.bitpanda.com/get-current-api-key> |
| Key scopes, delisted IDs and transaction status changes | <https://docs.public.bitpanda.com/changelog> |
| MCP tools (scope per endpoint) | <https://docs.public.bitpanda.com/mcp-tools> |
| Machine index | <https://docs.public.bitpanda.com/llms.txt> |

Bitpanda Pro, now One Trading, is a separate exchange with a different API
and is not covered here.

## The API

- **Base URL** `https://api.public.bitpanda.com`, paths under `/v1`. The
  legacy API (`https://api.bitpanda.com/v1`: `/wallets`, `/fiatwallets`,
  `/asset-wallets`, `/trades`, `/wallets/transactions`,
  `/fiatwallets/transactions`, `/assets/transactions/commodity`) is deprecated
  and is decommissioned on 31 January 2027. Kassiber does not use it. Its
  history endpoints are all replaced by `GET /v1/operations`.
- **Authentication**: the API key in the `x-api-key` header. No secret, no
  request signature. Keys are created under Account settings → API Keys
  (<https://app.bitpanda.com/my-account/apikey>), are shown once, expire after
  at most one year, and can be restricted to an IP allow list.
- Grant `trading` for assets and currencies and `transaction` for
  operations. The current key endpoint returns `data.scopes`.
  Kassiber also recognises `earn` and `balance` as read-only but needs
  neither. A write grant such as `trading-write`, `earn-write` or
  `card-write`, or any unknown scope, refuses the key.
- **Rate limits**: per user and group, in one-second windows. The `read`
  group (assets, currencies, portfolio, operations, tickers, earn configs)
  allows 50 requests per second; `trading_write` (quotes, trading limits)
  and `earn_write` allow 5. An exceeded limit answers `429 Too Many
  Requests` with `Retry-After` (seconds), `X-RateLimit-Limit`,
  `X-RateLimit-Remaining` and `X-RateLimit-Category`.
- **Paging**: cursor based. A page is `{"data": [...], "self_cursor",
  "next_cursor", "has_next_page"}`; the next page is requested with
  `cursor=<next_cursor>`. `page_size` defaults to 25 and allows 1 to 100.
  `/v1/currencies` is a single unpaged `{"data": [...]}`.
- **Errors**: documented as `{"error": {"code": "..."}}` with 400 (invalid
  query), 401 ("missing or invalid API key, or API key lacks the ... scope"),
  404 and 500.
- **Time**: `credited_at` is an ISO 8601 `date-time`; the examples use UTC
  (`...Z`).
- **Amounts**: decimal strings in `{"value", "asset_id", "currency_id"}`
  objects. Assets and fiat currencies are UUIDs; `/v1/assets` and
  `/v1/currencies` resolve them to symbols.

### `GET /v1/operations`

Query: `cursor`, `page_size`, `from`, `to` (date-time), `asset_id[]`,
`currency_id[]` (UUIDs). Each operation is `{operation_id, operation_type,
transactions: [...]}`; each transaction is:

| Field | Meaning (as documented, or as Kassiber reads it) |
| --- | --- |
| `transaction_id` | UUID; Kassiber's external id is `bitpanda:<transaction_id>` |
| `status` | Only `BOOKED_BALANCE_CHANGED` changes the wallet balance |
| `asset_id`, `currency_id` | the asset or fiat currency moved |
| `wallet_id`, `wallet_owner` | the Bitpanda wallet |
| `asset_amount` | the amount moved (`value` string with its asset or currency id) |
| `fee_amount` | a fee on this transaction, same shape |
| `transaction_type` | undocumented string |
| `flow` | `INCOMING` or `OUTGOING` |
| `order_id` | |
| `credited_at` | date-time |
| `asset_balance_after` | the wallet's balance after this transaction |
| `compensates`, `compensates_info` | the transaction this one reverses, and its types |
| `index_asset_id` | the crypto index a leg belongs to |
| `trade` | `{trade_id, fee, fee_percentage, rate, rate_with_fee, to_eur_rate}` for trade legs |

**What the docs do not say.** The values of `operation_type` and
`transaction_type` are not documented anywhere (every schema page shows
`string`); third-party integrations report the same gap. Nor do the docs say
whether `asset_amount` includes `fee_amount`, or how `trade.fee` relates to
the cash leg. Kassiber therefore maps by structure where the structure
decides, uses Bitpanda's export vocabulary (`deposit`, `withdrawal`,
`reward`) only where a type name is needed, and refuses everything else
(below). Real responses will show whether the vocabulary matches; until then
a refusal names the operation and its types so the user can report them.

## Request sequence

One `wallets sync-bitpanda` command, after the wallet is resolved and the
consent for this exact route is minted, sends only these GETs, each with
`Accept: application/json` and `x-api-key`:

1. `/v1/api-keys/current` checks the scopes above. An HTTP refusal
   or throttle cannot establish read-only access. The key label, allowed
   IPs and token fragment are discarded.
2. `/v1/assets?page_size=100[&cursor=...]` (paged): every listed asset's id,
   ticker and type. A BTC listing must have `type` equal to `crypto` and
   `group` equal to `cryptocoin` where supplied. A legacy listing without
   either field must be the sole BTC match. An ETF or stock can share
   that ticker and can never supply the BTC id. Anything other than one
   qualifying id fails with `protocol_error`. The other assets' tickers name
   what the sync skips, and in `crypto` scope what it imports (below).
3. `/v1/currencies`: fiat currency ids to codes.
4. `/v1/operations?page_size=100[&cursor=...]` until `has_next_page` is
   false, over the whole history (no `from`/`to`).
5. If booked legs or fees name asset UUIDs missing from the list, read
   `/v1/assets?id=<comma-separated UUIDs>&page_size=100` in batches of
   up to 25 distinct IDs. This resolves delisted holdings. The response
   can supply only IDs in that batch.

The [shared retry policy](rust-exchange-sync.md#retrying-a-page) covers HTTP
limits, interrupted reads and temporary service errors. A JSON
`rate_limit_exceeded` can also occur on a refused read. Other 401/403
responses fail as `auth_error`, with only the HTTP status and a known
code or `unknown`. Invalid or oversized pages, an empty continuation,
a missing or repeated cursor, a missing operation ID or conflicting
repeats refuse the sync. The assets and operations share a budget of
10,000 pages and 1,000,000 rows.

Kassiber never calls the quote, trading-limit-setting or earn-action
endpoints, never sends anything but GET, and never sends a body.

## Event mapping

Only transactions marked `BOOKED_BALANCE_CHANGED` participate in mapping,
fee allocation and the reported balance. `BOOKED_BALANCE_UNCHANGED`,
`CANCELLED`, `REJECTED`, `REFUNDED` and `OTHER` contribute no leg,
including when they carry the deprecated `-1` balance placeholder.
An absent or unrecognised status stops the import. The same transaction ID
cannot both affect and leave the balance unchanged during a read. If an
earlier import booked a transaction or fee now marked as having no balance
effect, the sync stops before saving new entries. It reports all matching
active local IDs for review across the book's Bitpanda connections.

**Asset scope** ([plan 24](../plan/24-crypto-assets.md)). BTC is always
imported. Other crypto assets (an asset whose `type` is `crypto`, or whose
`group` is `cryptocoin` or `stablecoin`) are imported only when the wallet's
`asset_scope` is `crypto` (`kassiber wallets update --wallet Bitpanda
--config '{"asset_scope": "crypto"}'`, or the desktop's toggle). Stocks,
ETFs, ETCs, metals, indices and leveraged products are never imported. Below,
an *imported asset* is BTC, plus every other crypto asset in `crypto` scope.

Only operations that touch an imported asset (a leg, a transaction's asset or
a fee) are read further; within them every transaction must parse strictly:
an id, a plain non-negative decimal amount (`"0.01"`, no sign, exponent, NaN
or number type), an imported asset's amount that is positive with at most 11
decimals (whole msat for BTC), a flow of `INCOMING`/`OUTGOING`, a fee that is
absent or a plain decimal, and a `credited_at` with an explicit offset
(stored as UTC, whole seconds). One refused operation stops the whole sync;
nothing is imported.

| Bitpanda event | Recognised by | Kassiber record |
| --- | --- | --- |
| BTC buy (including savings-plan buys) | one BTC leg with `trade`, `INCOMING`, against one fiat leg `OUTGOING` | `buy`; amount = BTC leg; exact `exchange_execution` pricing: `fiat_value` = the cash leg (what was paid), `fiat_currency` = its currency, `pricing_method = "bitpanda_api"`, `pricing_external_ref` = `trade_id` (else the operation id) |
| BTC sell | as above with the flows reversed | `sell`; `fiat_value` = the cash leg (what was received) |
| BTC deposit | one BTC leg, no trade, no cash, `operation_type` `deposit`, `INCOMING`, no fee | `deposit` (wallet movement, unpriced) |
| BTC withdrawal | one BTC leg, no trade, no cash, `operation_type` `withdrawal`, `OUTGOING` | `withdrawal`; a BTC fee is placed by the wallet's balances (below) |
| BTC reward (cashback, bonus, referral, staking) | one BTC leg, `operation_type` `reward`, `INCOMING`, no fee | `income`, unpriced (`journals process` holds it as `missing_spot_price` until priced) |
| Move between the user's own Bitpanda wallets | two or more legs of one imported asset, no trade, no cash, no fees, incoming total = outgoing total | skipped (`internal_btc_moves`, which counts these moves for every imported asset): the account's holding does not change |
| Buy, sell, deposit, withdrawal, reward of another crypto asset (`crypto` scope) | as the BTC rows above, with that asset's leg | the same records in that asset (`ETH`, `BEST`, ...); a withdrawal fee in the asset is placed by its wallet's balances |
| Crypto swap (`crypto` scope) | two legs of different imported assets flowing opposite ways, one with `trade`, no cash | two `swap` rows sharing `swap_ref` `bitpanda:<trade_id>` (else the operation id), unpriced: Bitpanda states no exact fiat value for a swap. The import pairs them (pair source `provider`) with the policy the profile's country recommends: carrying value in Austria, where crypto-to-crypto swaps are tax-neutral, taxable elsewhere. Either way journals hold both legs in review (`at_swap_link` in Austria, `missing_spot_price` elsewhere) until the user prices them |
| A trade or swap fee in a third imported asset (BEST, say) | `fee_amount` in an imported asset neither leg holds | its own `fee` row (`bitpanda:<transaction_id>:fee`), unpriced; a fee finer than 11 decimals is refused, naming that row, never rounded |
| Fiat deposit, withdrawal, card payment | every leg in a fiat currency | skipped (`fiat_only_operations`) |
| Operations with no imported asset: other crypto in `bitcoin` scope, metals, stocks, ETFs, ETCs, indices | no imported asset anywhere | skipped (`non_btc_operations`) and counted by ticker in `assets`: crypto under `skipped`, the rest under `excluded` |

Type names compare case-insensitively after trimming. A buy or sell is
recognised by its shape, whatever its `operation_type` (so savings plans and
other buy flavours need no name), unless the type says `deposit`,
`withdrawal` or `reward`, which contradicts trade details.

**Withdrawal fees.** Whether a withdrawal's `asset_amount` includes its BTC
`fee_amount` is not documented. Kassiber reads the wallet's
`asset_balance_after` from its previous BTC transaction (the latest earlier
`credited_at` in the same `wallet_id`, from the full history): `before -
amount - fee = after` stores the amount and the fee as given; `before -
amount = after` stores `amount - fee` sent plus the fee. With no earlier
transaction, a tie in time, a missing balance, or neither equation holding,
the withdrawal is refused.

**Trade fees.** Bitpanda quotes include the fee (`rate_with_fee`), so the
cash leg is the exact amount paid or received; that follows Kassiber's rule
that fiat fees raise a buy's cost and lower a sell's proceeds. `trade.fee`
stays in the raw evidence. A separate `fee_amount` on either leg (in cash, in
BTC, or in the traded asset) leaves it unknown whether the cash leg already
includes it, so the trade is refused. A fee in a third imported asset cannot
be part of either leg, so in `crypto` scope it becomes its own `fee` row; in
`bitcoin` scope a BEST fee is not an imported asset and the trade is refused.

### Refused (validation error, nothing imported)

Each names the operation and its types; the hint asks the user to record it
through the generic ledger after checking it in Bitpanda.

- any other `operation_type` on a lone BTC leg (staking moves, transfers to
  other users if typed otherwise, airdrops, unknown or missing types), or a
  type whose flow contradicts it;
- a `transaction_type` naming another event (`deposit`, `withdrawal`,
  `reward`, `buy`, `sell`) than the operation's movement type;
- reversals: any leg with `compensates`;
- an imported asset against an asset that is not imported: in `bitcoin`
  scope a crypto swap or a BEST-paid fee (the hint names the `crypto` scope),
  in any scope a trade against a metal, stock or index; an imported asset that
  appears only as a fee;
- in `crypto` scope, an asset ID still unknown after the targeted lookup,
  or a ticker two listed crypto assets share;
- a trade that is not one asset leg against one fiat leg or one leg of
  another imported asset (crypto index trades), legs flowing the same way, a
  cash leg of zero, or a currency Kassiber does not price;
- a trade or swap with a `fee_amount` in cash or in one of its legs' assets;
- an asset moving against cash without trade details;
- several legs that do not balance;
- a deposit or reward with a fee, a withdrawal fee in another asset, or a
  withdrawal BTC fee the balances cannot place;
- amounts that are negative, non-decimal, zero, finer than a msat (BTC) or
  than 11 decimals (another imported asset);
  times without an offset; a transaction's asset disagreeing with its
  amount's; a transaction without an id; an operation without a transaction
  list.

### Stored rows

Records go through the shared wallet coordinator exactly as the other
exchange syncs' do (source `bitpanda:api:<backend>`): deduplication by
external id and fingerprint, pricing updates, journal invalidation, import
runs. `raw_json` is `{operation_id, operation_type, transaction}` plus
`cash_transaction` for a trade, sorted. The envelope adds the framework's
`backend`, `backend_kind`, `backend_url` (redacted), `wallet`, `fetched` and
`input_format: "bitpanda_api"`, `skipped`:
`{"fiat_only_operations", "non_btc_operations", "internal_btc_moves"}` counts,
`assets` (`{scope, skipped: {TICKER: operations}, excluded: {TICKER:
operations}}`, plus `next_step` with the command that keeps the skipped
crypto), `swap_pairs` (pairs this sync authored), `provider_balance`
(below; BTC only), and, when Bitpanda's figure is known, `reported_balance`
(`{asset: "BTC", amount_msat, as_of, scope:
"wallets_balance_after_latest_transaction"}`), the shape every exchange that
states a balance reports ([exchange contract](exchange-contract.md)).

### Balance check

Each transaction's `asset_balance_after` is the Bitpanda wallet's balance
after it, and the sync reads the whole history. So Bitpanda's current BTC
balance is the sum, over its BTC wallets (`wallet_id`), of the balance after
each wallet's latest BTC transaction. This uses the operations already read,
with no request to `/v1/portfolio` and no `Balances` scope. Skipped internal
moves count, because they change which Bitpanda wallet holds the BTC; refused
operations stop the sync before any comparison.

After the import, `provider_balance` compares that figure with the Kassiber
wallet's book balance: its included BTC rows, inbound amounts less outbound
amounts and fees, in msat.

| `status` | Fields | When |
| --- | --- | --- |
| `matches` | `asset`, `provider_msat`, `book_msat`, `difference_msat` (`0`) | the two agree |
| `mismatch` | same; `difference_msat` = book − Bitpanda | they differ |
| `unavailable` | `asset`, `reason` | a BTC leg names no wallet; a wallet's latest BTC leg has no balance, a balance finer than a msat or in another asset; two legs at a wallet's latest time show different balances; or no BTC transaction at all |

The check is informational. It never changes, adds or refuses rows, and it
never guesses (no rounding, no earlier balance standing in for a missing
one). A mismatch usually means excluded transactions, rows added to the same
wallet from another source, or history the API did not return; it is
reported, not corrected.

A known figure is also stored as an `api` [balance
checkpoint](balance-checkpoints.md#exchange-syncs) of the wallet, which later
reads compare with the journals; an `unavailable` one stores none.

## Setup

1. In Bitpanda, open Account settings → API Keys → New API key
   (<https://app.bitpanda.com/my-account/apikey>). Grant only
   **transaction** and **trading**. Leave every write permission off.
   Optionally restrict the key to your IP address.
2. Store the key in a backend (the key goes to `token`; no secret is needed):

   ```bash
   kassiber backends create bitpanda-main --kind bitpanda \
     --url https://api.public.bitpanda.com --token-stdin
   ```
3. Sync:

   ```bash
   kassiber wallets sync-bitpanda --workspace W --profile P --backend bitpanda-main
   ```

   The command creates (or reuses) a wallet labelled `Bitpanda` of kind
   `bitpanda`, or imports into `--wallet`.

The key check rejects all write scopes before reading history, including
Trade, Earn and Card write access. Kassiber never sends a trading order.

## Privacy and consent

The sync is an explicit user command: no request starts before the CLI
mints a consent for this exact route (book, profile, wallet, kind, URL,
timeout, proxy), every request and the publication recheck the gate, and
offline mode stops it without writing. The key lives in the backend secret
boundary, is never logged or printed, and is withheld (with its percent- and
JSON-escaped spellings) from every error. Unexpected HTTP responses
disclose only the status. The adapter exposes only recognised error
codes or `unknown`. A saved backend grants no network permission. The
desktop contacts Bitpanda on an explicit test, preview or sync, including
the sync requested by a title-bar refresh. Launch, status and background
freshness remain local.

## Desktop and assistant

The desktop sets up and syncs Bitpanda like Kraken, Coinbase and Binance:
a key guide, Test connection (the current key's scopes, currencies and one
operations row), Create connection and Sync now; see
[exchange connections in the desktop](exchange-desktop.md). After Sync now,
the wallet's exchange card shows Bitpanda's balance against the book's
(masked when amounts are hidden), or that the history does not state it
unambiguously. No exchange sync
is exposed to the assistant, so neither is Bitpanda: no assistant tool calls
the Bitpanda API, and `ui.wallets.request_input` keeps the source list of the
AI tool catalog (`crates/ai/src/data/catalog.json`, generated from Python's
catalog and now maintained by hand). Adding either is a separate
consent and product decision.

## CSV export

`wallets import-bitpanda --file F [--wallet W]` imports the transaction
history CSV (Account → Transaction history → Export → Transaction history) as
an active custodial ledger, into the wallet `Bitpanda` unless `--wallet` names
another. The parser is `exchange_api/bitpanda/export.rs`. Bitpanda does not
document the file. The layout and readings below come from real exports, two
of them public, and the tests of other tools.

**Layout.** Up to 20 lines come before the header. They name the owner, their
birth date and email address. The transaction reader and preview skip those lines. An encrypted [original](imports.md#import-originals) includes the entire file. The header
starts with `Transaction ID` and `Timestamp`. Fields are separated by `;` or
`,`, decimals use a dot, `-` marks an empty cell, and times carry an offset.
`Fee percent` and `Tax Fiat` are missing in older exports. The older export
with `Status` and `Created at` columns is refused.

**Identity.** Records are `bitpanda:csv:<Transaction ID>`. No sample shows
whether these IDs are the API's, so a wallet takes one source only, as with
Binance: the export is refused in a wallet with a Bitpanda backend or API
rows, and the sync in a wallet with CSV rows. Do not import the same account
from both sources into two wallets either, because every transaction would
count twice.

| Row | Kassiber record |
| --- | --- |
| `buy` (`outgoing`), `sell` (`incoming`) | `buy` or `sell`, priced exactly at `Amount Fiat` (`pricing_method = "bitpanda_csv"`). `In/Out` states the cash's direction |
| a `sell` and a `buy` of two coins at most two seconds apart with the same `Amount Fiat` | one Bitpanda Swap: two paired `swap` rows, each valued at that cash amount |
| `deposit` of a coin | `deposit` |
| `withdrawal` | `withdrawal` of `Amount Asset`, with `Fee` on top |
| `reward`, `rewards` | `income` |
| `transfer(stake)`, `transfer(unstake)`, and the plain `transfer` of the same amount the other way at most two seconds apart | nothing: the coins stay the owner's |
| any other `transfer` of a coin | [`unclassified_movement`](imports.md#kraken-transfers), held for review. Bitpanda uses this type for moves from and to Bitpanda Pro, bonuses and older rewards. `Amount Fiat` is only the market value, never a purchase price |
| cash rows | skipped |
| other coins in `bitcoin` scope, and metals, stocks, ETFs and Cash Plus funds (`BCPEUR`) in any scope | skipped and counted by ticker in `assets` |

`Asset class` decides what is no coin. Older exports label some coins `Fiat`;
there the ticker decides.

**Market values in the CSV.** For deposits, withdrawals, rewards and
unclassified transfers, Kassiber uses a positive `Asset market price` in
the book currency, multiplied by `Amount Asset` before any withdrawal
fee. This works even when the fiat total rounds to zero. A positive
`Amount Fiat` in the book currency can supply the value if the unit
quote is unavailable. If both are positive and differ by more than half
a cent, or neither is usable, the movement stays unpriced. Stablecoins
have no assumed exchange rate.

These values are market observations (`fmv_provider`, `provider_sample`,
`bitpanda_csv_market`). They establish neither ownership nor acquisition
cost. Reimporting the same CSV into the same wallet fills missing prices
and preserves manual overrides. The API mapping is unchanged.

**Withdrawal fees.** The fee comes on top of the amount. A public export
shows it: 0.03600652 BTC bought, then 0.03594652 withdrawn with a fee of
0.00006.

**Refused**, naming the row, and nothing is imported:

- a buy, sell, deposit or reward with a `Fee`, and a buy or sell with a
  `Tax Fiat`: no real sample shows whether the amount includes it;
- a sell and a buy of two coins within two seconds with different cash
  amounts, or with several candidates: they may be one swap;
- a swap with BTC in `bitcoin` scope (the hint names the `crypto` scope);
- a withdrawal whose fee is missing or in another asset;
- a type not listed above, an `In/Out` that contradicts the type, an amount
  that is not a plain positive decimal or is finer than the book stores, and
  an ID repeated with other values.

[Smart Import](smart-import.md) recognizes the file too. In the desktop, Add
connection → Exchanges → **Bitpanda** asks whether to connect with a key or
import a file.

## Verification

- `crates/wallets/src/file_import/exchange_api/tests/bitpanda_api.rs`: a
  loopback fake built from the documented shapes: every mapped event, the
  request sequence and escaping, idempotent re-sync, both withdrawal-fee
  readings, the balance check (match, mismatch, each unavailable case),
  the `bitcoin`-scope tally and its hint, the `crypto`-scope rows (a priced
  ETH buy, a paired BTC -> ETH swap kept once across re-syncs, a BEST fee
  row) and each `crypto`-scope refusal, the write-scope refusal, auth errors and echoed keys, throttling
  and its exhaustion, malformed pages, the BTC asset lookup, each refusal
  above, consent, offline and missing-key refusals before any request.
- `crates/wallets/src/file_import/tests/bitpanda_csv.rs`: the CSV: every row
  type in both scopes, swap and staking pairs, held transfers, each refusal,
  repeat imports and the one-source rule.
- `crates/wallets/scripts/exchange_mutations.json`: the Bitpanda mutation
  entries, each killed by named tests (the `wallets-exchange` suite of
  `cargo run -p kassiber-mutation-check`).

The Python suites that drove the binary (`test_rust_bitpanda_api.py`: every
schema table on plaintext and SQLCipher books; `test_rust_bitpanda_cli.py`:
no egress from saving the backend or reading the book, offline mode, echoed
keys) were removed with Python under [plan 22](../plan/22-python-removal.md).
