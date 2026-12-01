# Exchange spec: Coinbase

- **Display name:** Coinbase
- **Slug:** coinbase
- **Spec status:** implemented, v2 accounts and transactions; Bitcoin by
  default, other crypto assets with the wallet's `crypto` asset scope
  ([plan 24](../plan/24-crypto-assets.md))
- **Integration shape:** API import

## Custodial model

Coinbase is a custodial exchange/wallet. Kassiber imports account rows into a
Coinbase provider wallet and keeps self-custody sync separate.

## Accounts and asset scope

`GET /v2/accounts` names each account's currency and Coinbase's own type for
it. Kassiber classifies an account from that type: `crypto` (BTC and LBTC are
always Bitcoin), `fiat`, or, for any other type, excluded (never imported). A
currency without a type falls back to its code.

Every sync reads every crypto account's transactions, in either scope; fiat
accounts never are, and an excluded account is counted once in
`assets.excluded` without reading it. The scope is a filter over the rows
([exchange contract](../reference/exchange-contract.md)):

- **`bitcoin` scope (default):** BTC rows are imported, and every other
  crypto asset's rows are counted in `assets.skipped`. An account listed
  without a currency is skipped.
- **`crypto` scope:** every crypto asset's rows are imported. An account
  listed without a currency is refused.

An account in another crypto asset without an id is refused in either scope.

## Implemented rows

- `buy`, `sell`, `trade` and `advanced_trade_fill` against fiat: exact
  `exchange_execution` pricing from Coinbase's fiat `native_amount`; a buy's
  `commission` is added to its cost.
- Crypto-to-crypto trades (`crypto` scope): two `swap` legs with a shared
  `swap_ref`, each valued at its fiat `native_amount` when usable, paired by
  the import.
  - A convert (`trade`) pairs its legs by Coinbase's `trade.id`. A convert
    with one leg among the crypto accounts has its other leg in a fiat
    account and stays a buy or sell.
  - An Advanced Trade fill on a crypto-quoted product (`advanced_trade_fill.product_id`,
    such as `ETH-BTC`) pairs by `order_id`. An order with several fills
    pairs each fill's legs by their shared time and `fill_price`.
  - The two amounts are what each account moved. A convert's spread and a
    fill's commission (in the quote asset) are inside them.
- `send`, `receive` and exchange transfer rows: deposits and withdrawals
  without pricing, booked only once Coinbase states them `completed`. Every
  row keys on Coinbase's transaction id (`coinbase:<id>`), so a send synced
  while `pending` keeps its identity when it completes. The chain hash stays
  in the stored row's `network.hash`, where custody reads it (sends and
  receives alike; see [custody scope](#custody-scope)).
  - A send's `amount` includes the network fee Coinbase states in
    `network.transaction_fee` (its own example: `-0.00133` BTC, a `0.00033`
    fee, `0.001` sent; rotki reads it the same way). Kassiber books what was
    sent (`amount` less the fee) with the fee apart, and where Coinbase also
    states `network.transaction_amount` in the send's asset, that must be
    what was sent.
  - A move Coinbase states stayed inside Coinbase (`network.status`
    `off_blockchain`, or a `to`/`from` whose `resource` is `user`,
    `account` or `email`) is marked `"normalized_network": "internal"` in
    its stored row. Any other send names its `to.address` (a deposit its
    `from.address`) as `_kassiber_address`, the destination custody's
    address veto compares with a matched owned output.
- `interest` (kind `interest`), `staking_reward` and `inflation_reward` (kind
  `staking`): inbound income without pricing.
- A buy, sell or convert whose `fee` Coinbase states in a crypto asset that
  is neither of the trade's assets: its own outbound `fee` row of that asset
  (`crypto` scope), once per trade.

## Custody scope

A BTC row whose `network` object names the `bitcoin` network (`name`, or
`network_name`) books on mainnet; the object is settlement data, never a
main/test declaration. An on-chain one (not inside Coinbase, as above)
takes its `network.hash` as its chain transaction, so a send or receive
whose hash an owned wallet observed can pair with it exactly once the exact
rule admits Coinbase
([exchange withdrawals that name their txid](../reference/custody-resolution.md#exchange-withdrawals-that-name-their-txid));
until then such a row stays as before, and a row without a hash can link by
[amount and time](../reference/custody-resolution.md#exchange-movements-without-a-txid).
A move inside Coinbase never matches a chain transaction or takes a chain
identity, whatever txid its row names. A row whose object names another
network, none, or is empty stays unscoped and is held. The book-network
gates read the object the same way: on a book bound to another network a
Coinbase BTC row naming `bitcoin` is refused at import and blocks journal
processing. Stored rows are read the same way, whichever build synced them.

A deposit or withdrawal an earlier build stored though Coinbase had not
completed it (its stored `status` is not `completed`, or it has none), or a
send whose stored amount still includes the network fee Coinbase states
(a nonzero `network.transaction_fee` and no stored fee), is held as
`coinbase_movement_repair_required`: it never links or books, and reports
wait. What clears it:

- **Status hold.** A re-sync that reads the movement `completed` (same
  Coinbase id, same amount and fee) refreshes the stored row's raw
  evidence, so the hold clears; a row the owner excluded while it was
  unsettled comes back into the book, once, as the same row (the sync
  lists it in `updated_records` with `excluded` among its changed fields).
  A row an active custody review anchors keeps its stored evidence and
  stays held; the sync names it in `coinbase_repair_kept`. Excluding the
  row also clears the hold (for a movement Coinbase never completed, that
  is the answer).
- **Fee hold.** The stored gross amount is never rewritten, so only the
  owner's answer clears it: a re-sync reports the send as a changed row;
  `--changed-rows import` stores Coinbase's values, and excluding the gross
  row then clears the hold. A pending send stored gross needs the same
  answer once Coinbase completed it.

## Safety decisions

- Unknown row types (`earn_payout`, `staking_transfer`, `tx`, and the
  others Coinbase documents) are refused, naming the type and row.
- Rows with fiat amounts below one cent are rejected for exact trade import.
- A crypto-to-crypto trade must have exactly one leg out and one leg in, in
  two different assets; a convert needs its `trade.id` and a fill its
  `product_id` and `order_id`.
- A `receive` with a negative amount is refused.
- A deposit or withdrawal Coinbase states `pending`, `canceled`, `expired`,
  `failed`, `waiting_for_clearing` or `waiting_for_signature` is left out
  and counted in the result's `skipped.unsettled_movements`, and so is one
  without a status or with a null one (Coinbase documents the field as
  required; none proves no settlement). One with a status Coinbase does
  not document is refused, naming the row.
- A send whose network fee is in another asset, states no amount, is
  negative, finer than 1 msat (BTC), not less than its amount, leaves a
  principal finer than 1 msat, or does not add up with
  `network.transaction_amount` is refused; so is a deposit arriving with a
  network fee.
- Amounts of assets other than Bitcoin finer than 11 decimals, or too large
  to store, are refused, naming the transaction, never rounded.
- In the `bitcoin` scope a BTC trade whose `fee` is in another crypto asset
  is refused rather than dropped.
- In the `bitcoin` scope the BTC leg of a convert (`trade`) or of a fill on a
  crypto-quoted product is refused, naming the row, the other asset and the
  command that sets the `crypto` scope. Booked alone, the BTC leg of a swap
  would be a fiat-priced sale or purchase (in an Austrian book, a realized
  gain on a tax-neutral swap). The legs are paired in either scope, from
  the BTC rows and the rows that share their trade or order, so another
  coin's trades never stop a Bitcoin wallet; a convert whose other leg is in
  a fiat account stays a buy or sell in both.

## Known gaps

- **Authentication.** Kassiber signs with Coinbase's legacy HMAC API keys.
  Coinbase expired those in February 2025 and accepts only CDP API keys,
  which sign a short-lived ES256 or Ed25519 JWT per request. Until Kassiber
  supports CDP keys, a sync against Coinbase's API fails authentication.
- **Books synced before 2026-12-01.** Earlier builds booked every
  movement whatever its status, stored a send's whole debit with no fee,
  and keyed a movement naming `network.hash` by that hash. Custody reads
  those stored rows as above (one-time `coinbase-network-scope-v1`
  rebuild; [database compatibility](../reference/database-compatibility.md#coinbase-network-objects)).
  Such a row is held for repair (above). A re-sync keeps an active stored
  row's hash id rather than storing the movement twice (and so does a row
  "Reset book data" kept, so its decisions bind again); a fee-bearing send
  then differs from the stored row and is reported as a changed row,
  never rewritten. Either answer converges: `--changed-rows import` stores
  Coinbase's values beside the gross row, and once the owner excludes the
  gross row the next sync matches the correction; excluding the gross row
  alone lets the next sync store the movement under `coinbase:<id>`. A
  stored movement Coinbase never completed stays held until excluded; one
  it completed since is refreshed by the re-sync (above).
- Only deposits and withdrawals are checked for their status; a buy, sell
  or convert is booked whatever its status.
- A wallet synced before the `bitcoin` scope refused converts may hold a
  convert's BTC leg as a `sell`. Turning on the `crypto` scope pairs that
  stored row with the new swap leg; the stored row keeps its kind.
