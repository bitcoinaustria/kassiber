# Exchange spec: Kraken

- **Display name:** Kraken
- **Slug:** kraken
- **Spec status:** implemented for the wallet’s asset scope
- **Integration shape:** API sync and [Spot Ledger CSV](../reference/imports.md#kraken-spot-ledger-csv)

## Custodial model

Kraken is a custodial exchange. Kassiber imports ledger rows into a Kraken
provider wallet while self-custody wallet sync remains separate. The wallet's
`asset_scope` filters the same events: `bitcoin` (the default) imports every
event that moves BTC/LBTC and counts every other asset it leaves out; `crypto`
imports every crypto asset ([plan 24](../plan/24-crypto-assets.md)).

## Reading the history

A key needs **Query closed orders & trades** and **Query ledger entries**.
Add **Query funds** for funding details. Use a separate key and paste the
entire base64 secret. The connection test reads only the first page of
each history. A longer preview may encounter a rate limit later.

Kassiber pages [trades](https://docs.kraken.com/api/docs/rest-api/get-trade-history/)
and [ledgers](https://docs.kraken.com/api/docs/rest-api/get-ledgers-info/)
using `with_cursor=true` and `cursor.next`. A cursor page may omit the
count or return zero or null. A positive total must agree across pages
and match the number of records at the end of that history. Inconsistent
counts stop the read with `protocol_error` before any rows are stored.
The client accepts legacy offset
counts if the first page has no continuation token. On full offset pages
Kraken can report a placeholder count of 150,000 trades or 250,000 ledger
entries, then one beyond the current row count past that threshold.
A full page ending exactly at either threshold requires one more request
to establish whether any rows remain.
Changing actual totals, repeated IDs or cursors and incomplete continuation
pages refuse the import. HTTP 200 responses
with a [rate limit](../reference/rust-exchange-sync.md#retrying-a-page)
retry the same page with a fresh nonce and signature. A preview can reuse
those pages locally if only Bitcoin can be imported.

## Implemented rows

- Private `Ledgers` deposit/withdrawal rows: wallet movement. A BTC row
  takes its on-chain txid from the settled on-chain `WithdrawStatus` or
  `DepositStatus` entry (by direction) with its `refid`, so an exact payout to
  (or deposit from) the owner's own wallet books as a transfer and one whose
  amount differs from the chain is held for review
  ([imports](../reference/imports.md#kraken-api)). One the status lists as
  `Bitcoin Lightning` is marked `normalized_network: "lightning"` and never
  pairs with an on-chain receipt; a withdrawal Kraken books back under the
  same `refid` (opposite amount and fee) is stored excluded with its
  reversal, also when an earlier sync had booked it.
- Private `Ledgers` trade rows paired to `TradesHistory`: fiat-quoted buys and
  sells with exact `exchange_execution` pricing.
- Buy Crypto (`spend`/`receive`) as priced buys and sells; staking and earn
  rewards (BTC in `XBT.M` too) as `income`; moves between spot, staking and
  earn balances and to other accounts of the same user skipped.
- Any other `transfer` (no subtype, Futures) is stored without booking it and
  waits for the owner's classification
  ([transfers](../reference/imports.md#kraken-transfers)).
- `crypto` scope only: crypto-to-crypto trades as two `swap` rows sharing the
  trade's `refid`; `KFEE` and other third-asset fee rows as `fee` rows.
  An incoming crypto leg whose ledger fee is in the same asset is stored net
  of that fee (100 DOT in, 0.1 DOT fee: 99.9 DOT); BTC rows are unchanged.

The [imports reference](../reference/imports.md#kraken-api) lists the full
mapping and Kraken's asset codes (`XXBT`, `ZEUR`, staking suffixes).

## Safety decisions

Trade rows without matching trade history, a single crypto leg without a fiat
quote, unknown ledger types or subtypes, asset codes that cannot be mapped
exactly, swaps that also move fiat, and amounts finer than 11 decimals fail
validation and import nothing. In the `bitcoin` scope a BTC trade against
another crypto asset is refused with the command that sets the `crypto`
scope, which imports both legs. Kraken Futures transfers, margin,
adjustments and other types need review: record them yourself with the
generic CSV/JSON import (a swap as two rows sharing a `swap_ref`), since the
generic ledger refuses another asset's leg.
