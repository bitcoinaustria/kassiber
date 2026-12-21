# Bitvavo

Rust only. The signed REST API (`wallets sync-bitvavo`, the user's own
View-only key) and the transaction-history CSV (`wallets import-bitvavo`)
share one mapping (`file_import/exchange_api/bitvavo.rs`, CSV reader
`file_import/bitvavo.rs`) and one id, `bitvavo:<transactionId>`, so both in
one wallet keep one record per transaction. Transport rules are the
[framework's](rust-exchange-sync.md). Sources (2026-11-12): [get started](https://docs.bitvavo.com/docs/get-started/),
[authentication](https://docs.bitvavo.com/docs/rest-api/introduction/),
[`GET /account/history`](https://docs.bitvavo.com/docs/rest-api/get-transaction-history/),
[`GET /balance`](https://docs.bitvavo.com/docs/rest-api/get-account-balance/),
[`GET /depositHistory`](https://docs.bitvavo.com/docs/rest-api/get-deposit-history/),
[`GET /withdrawalHistory`](https://docs.bitvavo.com/docs/rest-api/get-withdrawal-history/),
[fees](https://bitvavo.com/en/fees) (2026-12-01),
[errors](https://docs.bitvavo.com/docs/errors/),
[CSV export](https://support.bitvavo.com/hc/en-us/articles/44936625205137-How-can-I-download-my-tax-report). The CSV columns are
undocumented; public sample exports pin the layout.

## Key setup

In Bitvavo: Settings → API → **Add new API key**
(<https://account.bitvavo.com/user/api>), optionally whitelist this
computer's IP address, and tick only **View access** (leave Trade digital
assets, Withdraw digital assets, Internal Transfer, Administrative and
Include all subaccounts off). Confirm with 2FA and copy the key and secret,
which Bitvavo shows once. No endpoint reveals a key's
permissions, so Kassiber cannot refuse a key that could trade or withdraw;
it never sends a write request. Store the key in `token` and the secret in
`auth_header`:

```bash
kassiber backends create bitvavo-main --kind bitvavo \
  --url https://api.bitvavo.com \
  --token-fd 3 --auth-header-stdin 3<bitvavo-key.txt <bitvavo-secret.txt
kassiber wallets sync-bitvavo --backend bitvavo-main
kassiber wallets import-bitvavo --file bitvavo-transactions.csv
```

## API sync

Signed GETs only (`Bitvavo-Access-Key`, `-Timestamp` in ms, `-Window: 10000`,
`-Signature` = hex HMAC-SHA256 of timestamp + `GET` + path with the base
URL's own path, `/v2` and the query; re-signed on every retry):

1. `/v2/account/history?fromDate=0&toDate=<now>&page=<n>&maxItems=100` for
   `n = 1 … totalPages`. Each page must be the one asked for, hold at most
   100 rows and repeat the first page's `totalPages`; otherwise
   `protocol_error`. A repeated transaction must be identical. Empty
   continuation pages or rows with zero reported pages fail closed.
   The setup preview stops after reading the history. HTTP 429 and
   `errorCode: 105` retry the affected page, taking the millisecond
   reset header into account ([retry policy](rust-exchange-sync.md#retrying-a-page)).
2. `/v2/balance?symbol=BTC`: the envelope's `reported_balance`, scope
   `spot_available_plus_in_order` (`available` + `inOrder`, each whole msat
   by its own digits). Staking and other products are not in it. The sync
   stores it as an `api` [balance checkpoint](balance-checkpoints.md#exchange-syncs).
3. Only in the user's own sync (never the desktop's asset preview or key
   check), only when the mapped history has a BTC deposit (withdrawal), and
   only after every refusal: `/v2/depositHistory` (`/v2/withdrawalHistory`)
   `?symbol=BTC&limit=1000&start=0&end=<the history's end>`, paged by `end`
   = the oldest `timestamp` read (inclusive, identical repeats collapse; a
   full page that adds nothing fails `protocol_error`). These name the
   chain `txId` and address the ledger lacks. A ledger row gains
   `raw_json.txid` (stripped, lowercased, 64 hex) only from the one entry
   that fits it while fitting no other row: an entry whose `status` is
   `completed` (none, null or any other status never supplies a txid), the
   same amount in whole msat (a withdrawal's with or without its fee, and
   the same fee), at most a day apart, no other address. Only a `BTC` ledger
   row correlates; an `LBTC` row never does. A withdrawal also gains the
   entry's address as `_kassiber_address` when its own row names none. An
   unreadable BTC entry correlates nothing; nothing else refuses. Rows an
   earlier sync stored keep their evidence: a sync never rewrites a stored
   row.

Amounts are read only from JSON strings (a number-typed amount is refused).
A 401/403 fails `auth_error` with `details.http_status` and
`bitvavo_error_code`: a [documented](https://docs.bitvavo.com/docs/errors/)
number (101–112, 200–240, 300–317, 400–430) or `"unknown"`, never Bitvavo's
text; 311 (no View access), 307 (IP whitelist) and 305/306 (inactive key)
get their own hint. The desktop key check reads the balance and one history
row and reports `read_only: null`.

## CSV export

Transaction history → Export. Comma-separated UTF-8, optional BOM, header
`Timezone,Date,Time,Type,Currency,Amount,Quote Currency,Quote Price,Received / Paid Currency,Received / Paid Amount,Fee currency,Fee amount,Status,Transaction ID,Address`
(all but `Address` required). An active custodial ledger, imported in
`full` mode like Strike.

- `Date` `YYYY-MM-DD` and `Time` `HH:MM:SS[.fff]` are wall time in
  `Timezone`: `Europe/Amsterdam` or `UTC`. Other zones, and wall times the
  summer-time change skips or repeats, are refused.
- `Amount` is signed (negative when the row's currency leaves), `Received /
  Paid Amount` is the trade's quote side, after the fee, rounded to cents.
  Exponents (`1e-05`) are read exactly.
- A withdrawal's `Amount` includes the fee; Kassiber stores `|Amount| − fee`
  (in integer msat) as sent and the fee apart, as the API states them.
- `Status` `Completed`/`Distributed` import, `Pending`/`Canceled` rows are
  left out, any other status refuses the file.

## Mapping

The wallet's `asset_scope` ([other crypto assets](../plan/24-crypto-assets.md))
decides which transactions are read. Both sources report what the scope
left out in the envelope's `assets` (`skipped` by ticker, with the command
that turns the `crypto` scope on in `next_step`) and their swaps in
`swap_pairs`; the sync also keeps `skipped.fiat_only_transactions` and
`skipped.non_btc_transactions` (transactions the scope left out) and `skipped.cancelled_withdrawals`.

- `bitcoin` scope (the default): transactions with BTC on a side or as the
  fee are read; one without BTC is skipped, each other asset it moves
  counted once. A BTC trade against another crypto asset, a Convert with
  BTC, or a BTC trade whose fee is in another crypto asset is refused, the
  hint naming the scope command.
- `crypto` scope: every transaction with a crypto asset is read. Fiat-only
  transactions (EUR deposits, EUR affiliate payouts) are skipped in both.

| Type | Record |
| --- | --- |
| `buy`, `sell` against fiat | `buy`/`sell` of the asset, exact `exchange_execution` pricing: cost including the fiat fee, proceeds net of it |
| `buy`, `sell` against a crypto asset (`crypto` scope) | two unpriced `swap` legs, `bitvavo:<id>:out` and `bitvavo:<id>:in`, sharing `swap_ref` `bitvavo:<id>` |
| `convert_buy`, `convert_sell` (`crypto` scope) | the same two `swap` legs |
| `deposit` | `deposit`, unpriced wallet movement; the API's chain txid from the deposit history (above). A fee in its own asset is the sender's network fee (depositing digital assets is free at Bitvavo): the record stores the credited amount and no fee, the row keeps the figure |
| `withdrawal` | `withdrawal`: amount that left on chain, fee apart in the same asset; a BTC payout's `address` (`Address` in the CSV) as `raw_json._kassiber_address`, which custody compares with the matched receipt's output (a deposit's address is Bitvavo's own and is not marked); the API's chain txid from the withdrawal history |
| `withdrawal_cancelled` with its `withdrawal` | nothing: the credit returns the whole debit, so neither is booked (`skipped.cancelled_withdrawals` counts the pairs). A credit of the amount without the fee books the kept fee alone, a fee-only row `bitvavo:<withdrawal id>:fee` whose `raw_json` holds both entries (the credit under `_kassiber_cancelled_by`) |
| `internal_transfer`, `external_transferred_funds` | `deposit` or `withdrawal` of the side Bitvavo fills (a transfer between Bitvavo accounts; a balance brought over from LiteBit), with `raw_json.normalized_network` `internal`: never matched to a Bitcoin receipt by amount |
| `staking`, `fixed_staking` | `staking`, unpriced |
| `affiliate` | `income`, unpriced |

A `withdrawal_cancelled` credit pairs with the one earlier `withdrawal` of
its asset from the 14 days before it whose whole debit (or amount without
the fee) it returns, naming the same address where both name one; a
withdrawal stating no fee counts as fee zero. Every amount is read exactly
first: a BTC amount finer than a millisatoshi refuses even when a reversal
would pair it. In the CSV a withdrawal with status `Canceled` is never
booked but still pairs with its reversal credit (whole debit only). A credit
that fits none, or several, refuses the import. When an earlier sync or
import already stored the cancelled withdrawal, the sync or import refuses,
naming Kassiber's own transaction id and the `metadata records excluded set`
command, until the user excludes that row: it would otherwise stay a payment
or an automatic transfer link, and an import never rewrites a stored row.
The check runs under the import's write lock and includes matching active
Bitvavo bookings in other wallets of the same book.

A fee in a third crypto asset (`crypto` scope) is its own fee-only row
`bitvavo:<id>:fee`. A swap's fee in a traded asset is placed only from the
CSV export of a trade, which states the quote side after the fee: the paid
amount includes it (the `out` leg stores amount and fee apart), the
received amount is net of it. Other assets are stored to 11 decimals,
never rounded ([units](../plan/24-crypto-assets.md#decisions)).

Fiat trade values are checked against amount × price (one cent tolerance). The
CSV states the quote amount after the fee. The API does not document it:
the single reading that fits is used, and when both fit (a fee under two
cents) the sync refuses the trade: stored unpriced, `journals process` would
value it from the rates cache rather than what it cost or earned. Import the
CSV export, which states the fee, for such a wallet. Rows are stored oldest first by
their millisecond time. A row an import adds into a second that already
holds an order-sensitive row from an earlier import (the other direction, or
the same direction at another unit cost or fee per unit) is tagged
`same-second-order-uncertain` for review with it, since stored times are whole
seconds. An API sync records no source positions, so its own order-sensitive
rows sharing a second are tagged too; a CSV import keeps its
rows' order as their source positions.

## Refusals

One refused transaction stops the whole import, from either source, naming
the transaction id and type; record it through the generic ledger with its
fiat value. Refused: in `bitcoin` scope, BTC traded against a stablecoin or
altcoin (USDC, EURC, ETH…), a BTC fee on an altcoin trade and a Convert
with BTC; margin and loan rows; **every type the table does not list**
(`rebate`, `distribution`, `transfer`, corrections, unknown types), a
`withdrawal_cancelled` credit without its one withdrawal, an internal
transfer that does not move one asset one way; an asset code that is not a plain ticker; a fiat trade's fee
in its traded asset or another fiat currency; a swap's fee in a traded asset
from the API or in a Convert (neither says whether the amounts include it;
record a Convert yourself); a Convert without two crypto assets; a
trade without a price or whose amounts fit no reading; a movement with a
second asset or a fee Kassiber cannot place; a BTC amount finer than a
millisatoshi or another asset's finer than 11 decimals; a withdrawal whose
fee is as large as its amount.

The sync reads the whole history on every run, so an API trade between two
crypto assets with a fee in a traded asset refuses every sync of that wallet:
such a wallet cannot be synced. Import the transaction-history CSV export
into it instead, which states the fee, and import a newer export for later
history.
