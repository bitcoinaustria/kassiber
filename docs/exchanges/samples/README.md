# CSV examples for Smart Import

Use a disposable book. Save a CSV with its original filename and drop it into
Smart Import. Start with one example at a time. Some files deliberately share
transactions or IDs so importing the entire collection can cause overlaps.

For a quick check, try the [Kraken spot ledger](kraken/spot-ledgers.csv) in a
fresh EUR book. Expect one BTC purchase and one withdrawal. Dropping the same
file again should add nothing. Use a USD book for the Cash App purchase.

- **Bisq** — Select the trades and transactions files of the same language together.
- **Bitfinex** — Use the deposit file for a standalone import. The trades and
  ledgers files exercise cases that need additional evidence.
- **Order reports** — A purchase or sale may need a matching wallet payment
  before Kassiber can count it. A review item can be the expected result.
- **Filenames** — Aptoscan, ChangeTip, Deribit, Electrum, Subscan and Trezor
  use the filename to identify the account or units.

These synthetic examples cover supported CSV layouts for exchanges, wallets,
explorers and migration tools. They do not establish compatibility with every
real export or language. API-only sources and other file types are outside
this list.

| Provider | Example CSV |
| --- | --- |
| 21bitcoin | [Tax report](21bitcoin/tax-report.csv) |
| Accointing | [Buy BTC](accointing/accointing-buy.csv) |
| AdaLite | [Deposit ADA](adalite/adalite-deposit.csv) |
| Aptoscan | [Deposit APT](aptoscan/transfers-0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.csv) |
| Binance | [Auto invest](binance/auto-invest.csv) · [Dividends](binance/dividends.csv) · [History](binance/history.csv) |
| Binance.US | [Deposit BTC](binance_us/binance_us-deposit.csv) |
| Bisq | [Trades (DE)](bisq/tradeHistory-de.csv) · [Trades (EN)](bisq/tradeHistory.csv) · [Transactions (DE)](bisq/transactions-de.csv) · [Transactions (EN)](bisq/transactions.csv) |
| Bitcoin Core | [Deposit BTC](qtwallet/qtwallet-deposit.csv) |
| Bitcoin.de | [English](bitcoinde/transactions-en.csv) · [German](bitcoinde/transactions.csv) |
| BitcoinTaxes | [Mining BTC](bitcointaxes/bitcointaxes-mining.csv) |
| Bitfinex | [Deposit](bitfinex/deposit.csv) · [Ledgers](bitfinex/ledgers.csv) · [Movements](bitfinex/movements.csv) · [Trades](bitfinex/trades.csv) |
| Bitpanda | [Transactions](bitpanda/transactions.csv) |
| Bitstamp | [Account history](bitstamp/example.csv) · [Purchase](bitstamp/purchase.csv) |
| Bittrex | [Withdrawal BTC](bittrex/bittrex-withdrawal.csv) |
| Bittylicious | [Buy BTC](bittylicious/bittylicious-buy.csv) |
| BittyTax | [Deposit BTC](bittytax/bittytax-deposit.csv) |
| Bitvavo | [Transactions](bitvavo/transactions.csv) |
| Blockchain.com | [Buy BTC](blockchain/blockchain-buy.csv) |
| Blockchain.com Exchange | [Deposit BTC](blockchainexc/blockchainexc-deposit.csv) |
| Blockchair | [Deposit BTC](blockchair/blockchair-deposit.csv) |
| BlockFi | [Buy BTC](blockfi/blockfi-buy.csv) · [Interest ETH](blockfi/blockfi-interest.csv) |
| Blockpit | [Transactions](blockpit/transactions.csv) |
| Blockscout | [Deposit DAI](blockscout/blockscout-deposit.csv) |
| BloFin | [Deposit BTC](blofin/blofin-deposit.csv) |
| BnkToTheFuture | [Income BTC](bnktothefuture/bnktothefuture-income.csv) |
| BTCPay Server | [Transactions](btcpay/transactions.csv) |
| Bull Bitcoin | [Orders](bullbitcoin/orders.csv) · [Wallet](bullbitcoin/wallet.csv) |
| Bybit | [Deposit BTC](bybit/bybit-deposit.csv) · [Withdrawal ETH](bybit/bybit-withdrawal.csv) |
| Cash App | [Buy BTC](cashapp/cashapp-buy.csv) |
| Celsius | [Deposit BTC](celsius/celsius-deposit.csv) |
| CEX.IO | [Withdrawal BTC](cexio/cexio-withdrawal.csv) |
| Changelly | [Buy BTC](changelly/changelly-buy.csv) |
| ChangeTip | [Deposit BTC](changetip/changetip_user=example.csv) |
| Circle | [Buy BTC](circle/circle-buy.csv) |
| Coinbase | [Buy BTC](coinbase/coinbase-buy.csv) · [Sell BTC](coinbase/coinbase-sell.csv) |
| Coinbase Prime | [Deposit BTC](coinbaseprime/coinbaseprime-deposit.csv) |
| Coinbase Pro | [Buy BTC](coinbasepro/coinbasepro-buy.csv) |
| CoinCorner | [Deposit BTC](coincorner/coincorner-deposit.csv) |
| Coinfinity | [Orders](coinfinity/orders.csv) |
| Coinfloor | [Buy BTC](coinfloor/coinfloor-buy.csv) |
| CoinList | [Deposit BTC](coinlist/coinlist-deposit.csv) |
| Coinmetro | [Deposit BTC](coinmetro/coinmetro-deposit.csv) |
| Coinomi | [Deposit BTC](coinomi/coinomi-deposit.csv) |
| Coinos v3 | [History](coinosv3/coinos-history-2026-01-15.csv) |
| CoinTracker | [Deposit BTC](cointracker/cointracker-deposit.csv) |
| CoinTracking | [Swaps and fees](cointracking/mixed.csv) · [Purchase](cointracking/transactions.csv) |
| Crypto.com | [Deposit ETH](cryptocom/cryptocom-deposit.csv) |
| Cryptopia | [Deposit BTC](cryptopia/cryptopia-deposit.csv) · [Withdrawal BTC](cryptopia/cryptopia-withdrawal.csv) |
| Cryptsy | [Buy BTC](cryptsy/cryptsy-buy.csv) |
| DeFi Taxes | [Deposit ETH](defitaxes/defitaxes-deposit.csv) |
| Deribit | [Deposit BTC](deribit/transaction_log-123-BTC-history.csv) |
| Easy Crypto | [Buy BTC](easycrypto/easycrypto-buy.csv) |
| Electrum | [Withdrawal BTC](electrum/electrum_BTC.csv) |
| Eternl | [Deposit ADA](eternl/eternl-deposit.csv) |
| Etherscan | [Deposit ETH](etherscan/etherscan-deposit.csv) |
| Exodus | [Withdrawal ETH](exodus/exodus-withdrawal.csv) |
| FatStx | [Deposit STX](fatstx/fatstx-deposit.csv) |
| FTX | [Buy BTC](ftx/ftx-buy.csv) · [Sell BTC](ftx/ftx-sell.csv) · [Staking SOL](ftx/ftx-staking.csv) |
| Gate.io | [Deposit BTC](gateio/gateio-deposit.csv) |
| GateHub | [Deposit XRP](gatehub/gatehub-deposit.csv) |
| Gemini | [Buy BTC](gemini/gemini-buy.csv) |
| Gravity | [Deposit BTC](gravity/gravity-deposit.csv) |
| HandCash | [Withdrawal BSV](handcash/handcash-withdrawal.csv) |
| Helium | [Mining HNT](helium/helium-mining.csv) |
| HitBTC | [Deposit BTC](hitbtc/hitbtc-deposit.csv) |
| Hotbit | [Buy BTC](hotbit/hotbit-buy.csv) |
| Kinesis | [Buy BTC](kinesis/kinesis-buy.csv) |
| Koinly | [Deposit BTC](koinly/koinly-deposit.csv) · [Income ETH](koinly/koinly-income.csv) |
| Kraken | [Spot ledgers](kraken/spot-ledgers.csv) |
| KuCoin | [Buy BTC](kucoin/kucoin-buy.csv) · [Sell BTC](kucoin/kucoin-sell.csv) |
| LBank | [Deposit BTC](lbank/lbank-deposit.csv) |
| Ledger Live | [Operations](ledger-live/operations.csv) |
| Liquid | [Sell BTC](liquid/liquid-sell.csv) |
| Mercatox | [Withdrawal BTC](mercatox/mercatox-withdrawal.csv) |
| MEXC | [Deposit BTC](mexc/mexc-deposit.csv) · [Withdrawal BTC](mexc/mexc-withdrawal.csv) |
| MyMonero | [Deposit XMR](mymonero/mymonero-deposit.csv) |
| Nault | [Deposit XNO](nault/nault-deposit.csv) |
| Neon Wallet | [Deposit NEO](neonwallet/neonwallet-deposit.csv) |
| Nexo | [Interest ETH](nexo/nexo-interest.csv) |
| OKX | [Deposit BTC](okx/okx-deposit.csv) |
| Paxful | [Buy BTC](paxful/paxful-buy.csv) |
| PayPal | [Buy BTC](paypal/paypal-buy.csv) |
| Phoenix | [Payments](phoenix/payments.csv) |
| Pocket Bitcoin | [Orders](pocketbitcoin/orders.csv) |
| Poloniex | [Buy BTC](poloniex/poloniex-buy.csv) · [Withdrawal BTC](poloniex/poloniex-withdrawal.csv) |
| qTrade | [Sell BTC](qtrade/qtrade-sell.csv) |
| Relai | [Orders](relai/orders.csv) |
| Revolut | [Buy BTC](revolut/revolut-buy.csv) |
| River | [Transactions](river/transactions.csv) |
| Robinhood | [Withdrawal BTC](robinhood/robinhood-withdrawal.csv) |
| sFOX | [Buy BTC](sfox/sfox-buy.csv) |
| Snowtrace | [Withdrawal AVAX](snowtrace/snowtrace-withdrawal.csv) |
| StakeTax | [Deposit ATOM](staketax/staketax-deposit.csv) |
| Strike | [Transactions](strike/transactions.csv) |
| Subscan | [Withdrawal DOT](subscan/polkadot-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.csv) |
| SwissBorg | [Deposit BTC](swissborg/swissborg-deposit.csv) |
| Trade Republic | [Transactions](traderepublic/transactions.csv) |
| TradeOgre | [Withdrawal BTC](tradeogre/tradeogre-withdrawal.csv) |
| TradeSatoshi | [Deposit BTC](tradesatoshi/tradesatoshi-deposit.csv) |
| Trezor | [Withdrawal BTC](trezor/history_BTC.csv) |
| Trezor Suite | [Deposit BTC](trezorsuite/trezorsuite-deposit.csv) |
| Uphold | [Deposit BTC](uphold/uphold-deposit.csv) |
| Volt | [Withdrawal BTC](volt/volt-withdrawal.csv) |
| Voyager | [Deposit BTC](voyager/voyager-deposit.csv) |
| WhiteBIT | [Deposit BTC](whitebit/whitebit-deposit.csv) |
| Wirex | [Deposit BTC](wirex/wirex-deposit.csv) |
| Yoroi | [Withdrawal ADA](yoroi/yoroi-withdrawal.csv) |
| Zelcore | [Deposit KDA](zelcore/zelcore-deposit.csv) |
| Zerion | [Income ETH](zerion/zerion-income.csv) |
