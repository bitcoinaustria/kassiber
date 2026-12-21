# Bitstamp

Rust only. The signed API v2 (`wallets sync-bitstamp`, the user's own
read-only key) and the RFC 4180 transaction CSV (`wallets import-bitstamp`)
share one mapping (`file_import/exchange_api/bitstamp.rs`, CSV reader
`file_import/bitstamp.rs`) and one id, `bitstamp:<id>` with the id
zero-padded to 20 digits, so both in one wallet keep one record per
transaction. Transport rules are the [framework's](rust-exchange-sync.md).
Sources (2026-11-12): the official [API page](https://www.bitstamp.net/api/)
(its embedded OpenAPI document: authentication, `GetUserTransactions`,
`GetAccountBalancesForCurrency`, error codes, limits). Bitstamp does not
document the CSV export; its columns come from third-party parsers
([BittyTax](https://github.com/BittyTax/BittyTax/blob/master/src/bittytax/conv/parsers/bitstamp.py),
[raccoin](https://github.com/bjorn/raccoin/blob/main/src/bitstamp.rs)), and
[rotki](https://github.com/rotki/rotki/blob/develop/rotkehlchen/exchanges/bitstamp.py)
confirms the `since_id` cursor and the fee behaviour.

## Key setup

In Bitstamp: Settings → API access
(<https://www.bitstamp.net/settings/access-control/api/>) → new key. Turn on
only **Account balance** and **User transactions**; leave every order,
withdrawal, deposit and transfer permission off. Optionally restrict the key
to this computer's IP address, confirm with 2FA, copy the key and the secret
(shown once) and activate the key from Bitstamp's email. No read reveals a
key's other permissions, so Kassiber cannot refuse a key that could trade or
withdraw; it only calls the three read endpoints below. Bitstamp lists the
crypto transactions for the main account only; rotki reads them with the
same two permissions. A key bound to a sub
account reads that sub account.

```bash
kassiber backends create bitstamp-main --kind bitstamp \
  --url https://www.bitstamp.net \
  --token-fd 3 --auth-header-stdin 3<bitstamp-key.txt <bitstamp-secret.txt
kassiber wallets sync-bitstamp --backend bitstamp-main
kassiber wallets import-bitstamp --file bitstamp-transactions.csv
```

## API sync

Signed POSTs only: `X-Auth: BITSTAMP <key>`, `X-Auth-Nonce` (a fresh random
UUID v4 per attempt, retries included), `X-Auth-Timestamp` (ms),
`X-Auth-Version: v2`, `X-Auth-Signature` = hex HMAC-SHA256(secret,
`BITSTAMP <key>` ‖ `POST` ‖ host ‖ path ‖ content type ‖ nonce ‖ timestamp ‖
`v2` ‖ body). A request without a body sends no `Content-Type` and signs none.

1. `/api/v2/user_transactions/` with `limit=1000&since_id=<n>&sort=asc`,
   from `since_id=1`, then one past the last id read, until a page holds
   fewer than 1,000 rows. A page whose ids do not start at the cursor and
   strictly rise fails closed.
2. Only when the history has a BTC deposit or withdrawal:
   `/api/v2/crypto-transactions/` with `limit=1000&offset=<n>`, from 0, until
   a page lists fewer than 1,000 entries ([crypto
   transactions](#crypto-transactions)).
3. `/api/v2/account_balances/btc/`: the envelope's `reported_balance`, scope
   `account_available_plus_reserved` (`total`, which must equal `available`
   + `reserved`, each whole msat by its own digits). The sync stores it as an
   `api` [balance checkpoint](balance-checkpoints.md#exchange-syncs).

Responses are read from their exact JSON lexemes (integers as integers,
other numbers as decimal text, never through `f64`). A 400/401/403 or a 200
`{"status": "error"}` fails with `details.http_status` and `bitstamp_code`:
a documented code (`API0001`–`API0021`, `400.002`, `400.067`, `400.068`) or
`"unknown"`, never Bitstamp's text. Key codes are `auth_error` with a hint
(`API0002` IP, `API0003` permission, `API0004`/`API0017`/`API0018` clock,
`API0005` secret, `API0006` frozen account); the rate-limit codes are
[retried on the same page](rust-exchange-sync.md#retrying-a-page)
with a fresh nonce and signature, including in an HTTP 200 answer.
Exhaustion returns `rate_limited`. The setup preview reads only user
transactions. The desktop key check reads the balance and one
transaction (`limit=1&offset=0&sort=asc`) and reports `read_only: null`.

Malformed pages fail `protocol_error` (not JSON, not a list, a row without
an id) or `validation` naming the row: no numeric type, a time that is not
`YYYY-MM-DD HH:MM:SS[.ffffff]`, a negative or non-decimal fee, or any
currency amount or pair rate, of any asset, that is null or not a plain
decimal. Times have no documented zone and are read as UTC.

## Crypto transactions

The user transactions never name a chain transaction. Bitstamp's
`GetCryptoUserTransactions` (2026-12-01, its embedded OpenAPI document)
lists `deposits` (`currency`, `network`, `txid`, `amount`, Unix `datetime`,
review `status`) and `withdrawals` (`currency`, `network`,
`destinationAddress`, `txid`, null while processing, `amount`, `datetime`),
with no id shared with the user transactions. A sync reads them in the same
user-triggered sync, after the history, and gives a type 0 or 1 BTC row
(never 14 or 35) the entry's txid, lowercased in `raw_json.txid`, and a
withdrawal's `destinationAddress` as given in `raw_json._kassiber_address`,
only when the two correlate one to one, as rotki pairs them
(`rotkehlchen/exchanges/bitstamp.py`):

- the entry is of the row's direction, `currency` BTC, `network` `bitcoin`,
  with a 64-hex txid and a positive whole-msat `amount`; a deposit has no
  review `status` or `FINALIZED` (never `PENDING`, `IN_PROCESSING`,
  `REVERTED` or `REJECTED`);
- its `amount` is the row's exactly: a deposit's amount (a deposit with a
  fee is refused anyway), a withdrawal's amount plus its fee;
- it is dated within an hour of the row;
- no other entry fits the row and the entry fits no other row.

Anything else leaves the row as the ledger states it, which can still link
to the owner's wallet [by amount and
time](custody-resolution.md#exchange-movements-without-a-txid) while it has
no txid. The row's id stays `bitstamp:<id>`. A key Bitstamp refuses them (a
sub-account key), an answer Kassiber cannot read, or more entries than the
[row cap](rust-exchange-sync.md) never fails the sync: every row imports
and `assets.next_step` says what the rows miss. A later sync gives a stored
row the txid and destination it has since learned, also a row the CSV
stored first (its own raw row keeps every column and gains the two fields),
changing nothing else, unless a custody review already anchors it. Both
sides are indexed by direction and amount and searched by time, so the
correlation stays `O(n log n)` for a history at the row cap; a provider time
at the ends of the integer range never reaches the hour around a row. The
desktop's setup preview never reads the crypto transactions; only the sync
does. A deposit's addresses are not
stored as `_kassiber_address`: `destinationAddress` is Bitstamp's own, and
`originator_address` is what the depositor declared.

## CSV export

Transaction history → export all in the **RFC 4180** format. Header:
`ID,Account,Type,Subtype,Datetime,Amount,Amount currency,Value,Value currency,Rate,Rate currency,Fee,Fee currency,Order ID`.
An active custodial ledger, imported in `full` mode like Strike.

- `ID` is the API's transaction id (assumption from third-party parsers).
- `Type` `Deposit`, `Withdrawal`, `Market` (`Subtype` `Buy`/`Sell`),
  `Referral reward`, `Staking reward`, `Sub Account Transfer`, `Inter
  Account Transfer` map to the API's types; any other type is unknown.
- `Datetime` `YYYY-MM-DDTHH:MM:SS[.ffffff]` with `Z`, `±HH:MM` or no zone
  (UTC). `Amount`, `Value`, `Rate`, `Fee` are unsigned decimals; the type
  gives the direction. Outside a market row a `Value` is a second currency
  leg. An empty `Fee` is no fee; `Fee currency` is checked.
- Refused by name: the legacy export (`Type,Datetime,Account,Amount,Value,Rate,Fee,Sub Type`,
  no ids), a missing column, several `Account` values, a repeated `ID`
  with different values, a transfer of a kept asset between accounts (the export does
  not sign it; sync that account through the API), a market row of a kept asset that is
  neither Buy nor Sell.

## Mapping

The wallet's `asset_scope` ([other crypto assets](../plan/24-crypto-assets.md))
decides which assets are kept: BTC in `bitcoin` scope (the default), every
crypto asset in `crypto` scope. A transaction is read when it moves a kept
asset or charges a fee in one. Others are skipped: both sources report each
other asset a skipped transaction moves (an unknown CSV type too), counted
once per transaction, in the envelope's `assets` (`skipped` by ticker, with
the command that turns the `crypto` scope on in `next_step`) and their swaps
in `swap_pairs`; the sync also keeps `skipped.fiat_only_transactions` and
`skipped.non_btc_transactions`.

| Type | Record |
| --- | --- |
| 0 deposit (positive amount, no fee) | `deposit`, unpriced |
| 1 withdrawal (negative amount) | `withdrawal`, the `fee` on top in the same asset |
| 14 sub account, 35 inter account transfer | `deposit` or `withdrawal` by sign |
| 2 market trade, 36 simple buy: a kept asset against one fiat currency | `buy`/`sell`, exact `exchange_execution` pricing, `pricing_method` `bitstamp`: the fiat amount plus the fee for a buy, minus it for a sell |
| 2, 36: two crypto assets (`crypto` scope, e.g. `eth_btc`) | two unpriced `swap` legs, `bitstamp:<id>:out` and `bitstamp:<id>:in`, sharing `swap_ref` `bitstamp:<id>` |
| 32 referral reward (positive amount, no fee) | `income`, unpriced |

A trade's quote amount must equal its base amount × the `<base>_<quote>`
rate within one unit of each one's last written digit, so it excludes the
fee; a fee inside that tolerance fits both readings and is refused. The API
leaves the fee's currency implied (read as the trade's quote currency, the
asset a withdrawal moves); the withdrawal fee is assumed to be charged on
top (rotki's matching supports this; the reported balance lets a checkpoint
catch a different reading). A swap's quote leg carries the fee as a fiat
trade's cash does: a buy's outgoing leg pays it on top (amount and fee
apart), a sale's incoming leg is net of it. A fee the CSV states in a third
kept asset is its own fee-only row `bitstamp:<id>:fee`. Other assets are
stored to 11 decimals, never rounded.

Rows are stored oldest first by microsecond time, then id. A row a later
import adds into a second that already holds an order-sensitive row (the
other direction, or the same direction at another unit cost or fee per
unit) from an earlier import (either route) is tagged
`same-second-order-uncertain`,
as for [Bitvavo](bitvavo.md). The API sync takes a BTC deposit's or
withdrawal's txid from the [crypto transactions](#crypto-transactions) when
exactly one entry fits it; the CSV and the rows they do not name carry no
txid, and pairing those with on-chain wallets uses amount and time.

Bitstamp rate-limits per key: two syncs running at once with the same key
(two books, or the desktop and the CLI) may fail `rate_limited`; sync again
once the other has finished.

## Refusals

One refused transaction stops the whole import, from either source,
naming the transaction id and type; record it through the generic ledger
with its fiat value. Refused: in `bitcoin` scope, BTC traded against an
altcoin or stablecoin (`eth_btc`, USDT, USDC…) naming the coin and the
scope command, or a fee in another crypto asset; a fee in another fiat
currency or a traded asset (CSV); a fee in a kept asset on a row without
one kept amount, or two kept assets outside a trade; staking, conversions,
settlements and derivatives (25–27, 33, 53, 55, 58–61); **every
undocumented type** (API codes outside the table, unknown CSV types); a fee
that is not stated (API `fee` absent or null) or charged without any
amount; a trade without a rate between its two assets, with both moving
the same way, off its rate, with a fee too small to place or exceeding its
proceeds, or with more than 28 written digits; a deposit or withdrawal
moving the wrong way, with a second currency, or with a fee Kassiber cannot
place; a referral that is not a plain credit; an unsigned CSV transfer of
a kept asset; a BTC amount or fee finer than a millisatoshi, or another
asset's finer than 11 decimals.
