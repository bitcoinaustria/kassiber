# Exchange spec: Binance

- **Display name:** Binance
- **Slug:** binance
- **Spec status:** implemented: BTC through the API, the complete ledger
  through the Transaction History CSV
- **Integration shape:** BTC-only API sync, Transaction History CSV (every
  asset, through the [exchange contract](../reference/exchange-contract.md)),
  supplemental CSV

## Custodial model

Binance is a custodial exchange. Kassiber keeps Binance exchange/order evidence
in a Binance provider wallet and leaves later self-custody descriptor sync as
separate reconciliation evidence.

## Implemented rows

- API fiat-payment BTC buys: exact `exchange_execution` pricing.
- API BTC deposits/withdrawals (settled statuses only, per direction):
  wallet movement under Binance's own movement id, no exact execution
  pricing. An on-chain one (rail `BTC` or `SEGWITBTC`, a 64-hex `txId`, not
  a transfer between Binance accounts) is scoped to its transaction, so one
  that is exactly the owner's own outputs books as a transfer
  ([custody](../reference/custody-resolution.md#exchange-withdrawals-that-name-their-txid)).
  One without a txid links by exact amount and time
  ([custody](../reference/custody-resolution.md#exchange-movements-without-a-txid)).
  An on-chain withdrawal names its mainnet destination address. A Lightning
  one imports as an off-chain movement without its invoice; one naming no
  rail imports without a chain identity; one on a token network (`BSC`,
  `ETH`, ...) is left out and counted
  ([imports](../reference/imports.md#binance-api-and-supplemental-csv)).
- API BTC dividend/income rows: inbound income/mining, no exact execution
  pricing.
- API Convert orders between BTC and fiat: a buy or sell priced at the fiat
  side; between BTC and another coin: refused (the API never books the other
  coin). The API reads no spot trades; each sync says so and compares the
  spot BTC balance.
- Transaction History CSV (Orders → Transaction History → Export, all
  statements): Binance's complete ledger, spot trades included; trades per
  second and account, deposits, withdrawals, rewards, and matched moves
  between Binance wallets, filtered by the wallet's asset scope; a BTC
  deposit or withdrawal's remark marks a fee-included withdrawal or an
  off-chain rail. Never in the
  same wallet as the API sync or the supplemental CSV, since the export has
  no ids. See
  [imports](../reference/imports.md#binance-transaction-history-csv).
- Supplemental CSV autoinvest BTC rows funded by fiat: exact
  `exchange_execution` pricing.
- Supplemental CSV BTC dividend/mining rows: inbound income/mining, no exact
  execution pricing.
- Supplemental CSV rows of other coins: counted in `assets.skipped` in the
  `bitcoin` scope, imported the same way in the `crypto` scope. Refusals
  name the row.

## Deferred

Spot trades through the API (pair crawling cannot be proven complete; the
Transaction History CSV covers them), altcoin staking/locked-savings principal
bookkeeping, and mining subaccounts that require an extra username are
deferred. They are altcoin-heavy
or need explicit provider controls before Kassiber can fail safe.
