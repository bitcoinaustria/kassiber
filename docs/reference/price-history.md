# Price history

Journal processing prices a transaction from the local rates cache: the newest
sample at or before it, no older than the book's limit
(`max_rate_age_minutes`). The cache holds any coin in euro or US dollar. Live
providers (Coinbase Exchange, CoinGecko, mempool) fetch Bitcoin only; the other
coins come from Kraken's hourly history.

## Loading missing prices

Settings → Market data shows **Missing prices** when the open book has
transactions without a price and without a cached one to take. A missing-price
card in Review offers the same. One press (`ui.rates.history.fetch`, CLI
`rates sync --source kraken [--pair ETH-EUR]`) loads what is missing:

1. Kraken publishes its whole history as one ZIP file of about 10 GB in several
   parts. Kassiber reads its directory (under 1 MB) with an HTTP range request
   and then only the hourly files of the coins concerned (at most a few MB each).
2. The time after the archive's last quarter comes from Kraken's public candles:
   hourly for 30 days, every four hours for 120 days, daily for 720 days. The
   last two are marked as approximate prices.
3. The prices are stored from the coin's first transaction on. The desktop then
   recalculates the journals; `rates sync` leaves that to `journals process`.

The download runs beside the app and holds no part of the book. Only the
finished prices are written, in one transaction. A failure keeps the coins read
before it and names the reason. Switching the book, locking, going offline or
stopping the chat that started it stops it.

`ui.rates.history.status` lists the coins from the book alone. Opening the page
or Review contacts nobody; offline mode and `KASSIBER_NO_EGRESS` refuse the
download before any connection.

The assistant and external agents have the same download as
`ui_rates_history_fetch` (MCP `rates_history_fetch`, from the `operator` grant).
It writes and egresses, so it needs the same consent as the other networked
writes: a card, unless the user allowed the tool for the chat or gave full
access. The chat waits for the answer while the app stays usable.

**What Kraken learns:** the IP address and which coins are asked for. No date,
amount or identifier is part of a request, since a coin's whole file is read.

**Codes that name different coins** (LUNA, REP, BTT and their variants) are
never asked for. A price of the wrong coin is worse than none, so the owner
enters it. The same goes for coins Kraken does not list.

## A downloaded archive

`rates sync --source kraken-csv --path …` and Settings → Market data →
Advanced import a downloaded archive, an update or single CSV files. Without
`--pair`, Kassiber takes Bitcoin and the coins in this database's books, and
ignores the rest. Bitcoin takes the finest candles there are; other coins take
hourly ones before minute ones. Prices from the download above and from a local
archive are the same rows (`kraken-csv`, `ohlcvt_csv`), so either can complete
the other; a download never replaces a finer candle. Public candles say `ohlc_api`.

## Swaps have one value

A swap is one trade, so both legs carry one value
(`crates/journals/src/prebuild/pricing.rs`):

- With a Bitcoin leg, its cached price decides, also when the cache knows the
  other coin.
- Between two other coins, the one given up decides, or the only one with a
  price.
- A transfer of one coin between own wallets is no swap; each side keeps the
  price of its own time.
- A price that did not come from the cache is never replaced, and lends nothing.

The value is derived again on every run, so unpairing a swap leaves nothing
stale behind.
