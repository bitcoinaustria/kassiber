# CSV examples for Smart Import

Use a disposable book. Save a CSV with its original filename and drop it into
Smart Import. Start with one example at a time. Some files deliberately share
transactions or IDs so importing the entire collection can cause overlaps.

For a quick check, try the [Kraken spot ledger](kraken/spot-ledgers.csv) in a
fresh EUR book. Expect one BTC purchase and one withdrawal. Dropping the same
file again should add nothing.

- **Bisq** — Select the trades and transactions files of the same language together.
- **Bitfinex** — Use the deposit file for a standalone import. The trades and
  ledgers files exercise cases that need additional evidence.
- **Order reports** — A purchase or sale may need a matching wallet payment
  before Kassiber can count it. A review item can be the expected result.

These synthetic examples cover supported CSV layouts for exchanges, wallets,
explorers and migration tools. They do not establish compatibility with every
real export or language. API-only sources and other file types are outside
this list.

| Provider | Example CSV |
| --- | --- |
| 21bitcoin | [Tax report](21bitcoin/tax-report.csv) |
| Binance | [Auto invest](binance/auto-invest.csv) · [Dividends](binance/dividends.csv) · [History](binance/history.csv) |
| Bisq | [Trades (DE)](bisq/tradeHistory-de.csv) · [Trades (EN)](bisq/tradeHistory.csv) · [Transactions (DE)](bisq/transactions-de.csv) · [Transactions (EN)](bisq/transactions.csv) |
| Bitcoin.de | [English](bitcoinde/transactions-en.csv) · [German](bitcoinde/transactions.csv) |
| Bitfinex | [Deposit](bitfinex/deposit.csv) · [Ledgers](bitfinex/ledgers.csv) · [Movements](bitfinex/movements.csv) · [Trades](bitfinex/trades.csv) |
| Bitpanda | [Transactions](bitpanda/transactions.csv) |
| Bitstamp | [Account history](bitstamp/example.csv) · [Purchase](bitstamp/purchase.csv) |
| Bitvavo | [Transactions](bitvavo/transactions.csv) |
| Blockpit | [Transactions](blockpit/transactions.csv) |
| BTCPay Server | [Transactions](btcpay/transactions.csv) |
| Bull Bitcoin | [Orders](bullbitcoin/orders.csv) · [Wallet](bullbitcoin/wallet.csv) |
| Coinfinity | [Orders](coinfinity/orders.csv) |
| Coinos v3 | [History](coinosv3/coinos-history-2026-01-15.csv) |
| CoinTracking | [Swaps and fees](cointracking/mixed.csv) · [Purchase](cointracking/transactions.csv) |
| Kraken | [Spot ledgers](kraken/spot-ledgers.csv) |
| Ledger Live | [Operations](ledger-live/operations.csv) |
| Phoenix | [Payments](phoenix/payments.csv) |
| Pocket Bitcoin | [Orders](pocketbitcoin/orders.csv) |
| Relai | [Orders](relai/orders.csv) |
| River | [Transactions](river/transactions.csv) |
| Strike | [Transactions](strike/transactions.csv) |
| Trade Republic | [Transactions](traderepublic/transactions.csv) |
